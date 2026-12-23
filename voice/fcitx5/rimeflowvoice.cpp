// Push-to-talk speech input for Rime Flow. SPDX-License-Identifier: GPL-3.0-or-later
//
// Hold the key and speak, let go, and the sentence appears as a candidate. Only confirming it
// puts text into the application. A session belongs to the input box it started in: once that
// box loses focus the session is over, and whatever the core still sends is ignored.
#include <algorithm>
#include <cerrno>
#include <csignal>
#include <fcitx-config/configuration.h>
#include <fcitx-config/iniparser.h>
#include <fcitx-utils/event.h>
#include <fcitx-utils/standardpaths.h>
#include <fcitx-utils/unixfd.h>
#include <fcitx-utils/utf8.h>
#include <fcitx/addonfactory.h>
#include <fcitx/addoninstance.h>
#include <fcitx/addonmanager.h>
#include <fcitx/candidatelist.h>
#include <fcitx/event.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputpanel.h>
#include <fcitx/instance.h>
#include <fcntl.h>
#include <optional>
#include <spawn.h>
#include <string_view>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

namespace {
using namespace fcitx;

#ifndef RIMEFLOW_CORE
#define RIMEFLOW_CORE "/usr/lib/rime-flow/rime-flow-voice"
#endif
#ifndef RIMEFLOW_MODEL
#define RIMEFLOW_MODEL "/usr/share/rime-flow/voice-model"
#endif

FCITX_CONFIGURATION(
    VoiceConfig,
    Option<bool> enabled{this, "Enabled", "启用语音输入", true};
    Option<Key> trigger{this, "TriggerKey", "按住说话", Key(FcitxKey_Alt_R)};
    Option<std::string> core{this, "Core", "语音核心程序", RIMEFLOW_CORE};
    Option<std::string> model{this, "Model", "模型目录", RIMEFLOW_MODEL};
    Option<std::string> rime{this, "Rime", "Rime 用户目录，留空用 Fcitx5 的。词表是其中的 mixed-input/terms.tsv", ""};
    Option<std::string> recordings{this, "Recordings", "保存录音和识别结果的目录，留空不保存", ""};);

constexpr char ConfigFile[] = "conf/rimeflowvoice.conf";

class Voice final : public AddonInstance {
public:
    explicit Voice(Instance *instance) : instance_(instance) {
        readAsIni(config_, ConfigFile);
        watchers_.push_back(instance_->watchEvent(
            EventType::InputContextKeyEvent, EventWatcherPhase::PreInputMethod,
            [this](Event &event) { key(static_cast<KeyEvent &>(event)); }));
        for (auto type : {EventType::InputContextFocusOut, EventType::InputContextDestroyed}) {
            watchers_.push_back(instance_->watchEvent(
                type, EventWatcherPhase::PreInputMethod, [this](Event &event) {
                    if (state_ != State::Idle &&
                        static_cast<InputContextEvent &>(event).inputContext() == box_.get()) {
                        if (event.type() == EventType::InputContextDestroyed) {
                            box_.unwatch(); // half destroyed, so its panel must not be touched
                        }
                        cancel();
                    }
                }));
        }
    }

    ~Voice() override {
        cancel();
        stopCore();
    }

    const Configuration *getConfig() const override { return &config_; }
    void setConfig(const RawConfig &raw) override {
        config_.load(raw, true);
        safeSaveAsIni(config_, ConfigFile);
        cancel();
        stopCore(); // the next key press starts it with the new settings
    }
    void reloadConfig() override {
        readAsIni(config_, ConfigFile);
        cancel();
        stopCore();
    }

private:
    enum class State { Idle, Recording, Recognizing, Confirming, Failed };
    static constexpr int Whole = -1, Dropped = -1;
    static constexpr size_t AllWordsLimit = 20; // Unicode code points in the original final

    struct Piece {
        std::vector<std::string> options; // what was recognized, then replacements
        int chosen = 0;

        std::string text() const { return chosen == Dropped ? "" : options[chosen]; }
        // Spaces and punctuation are passed over.
        bool word(bool allWords) const {
            if (!allWords) {
                return std::any_of(options[0].begin(), options[0].end(), [](unsigned char ch) {
                    return ('a' <= ch && ch <= 'z') || ('A' <= ch && ch <= 'Z');
                });
            }
            const auto c = static_cast<unsigned char>(options[0][0]);
            return options.size() > 1 || std::isalnum(c) || (c >= 0xe4 && c <= 0xe9);
        }
    };

    void key(KeyEvent &event) {
        auto *box = event.inputContext();
        // A config change can cancel a session or change the trigger while a key is down.
        // Match physical keys where available, irrespective of modifiers on release.
        const auto raw = event.origKey();
        const int keyId = raw.code() ? raw.code() : -static_cast<int>(raw.sym());
        const auto held = std::find(held_.begin(), held_.end(), keyId);
        if (event.isRelease()) {
            if (held != held_.end()) {
                held_.erase(held);
                if (state_ == State::Recording && keyId == recordingKey_) {
                    send("stop");
                    state_ = State::Recognizing;
                }
                event.filterAndAccept();
            }
            return;
        }
        if (!*config_.enabled) {
            if (held != held_.end()) {
                event.filterAndAccept(); // repeat of a press already taken
            }
            return;
        }
        auto take = [&] {
            if (held == held_.end()) {
                held_.push_back(keyId);
            }
            event.filterAndAccept();
        };
        if (event.rawKey().sym() == config_.trigger->sym() && config_.trigger->sym() != FcitxKey_None) {
            if (state_ != State::Recording) {
                cancel();
                if (!canListen(box)) {
                    return;
                }
                recordingKey_ = keyId;
                listen(box);
            }
            return take();
        }
        if (state_ == State::Idle || box_.get() != box || event.key().isModifier()) {
            return;
        }
        if (event.key().check(FcitxKey_Escape)) {
            if (focus_ != Whole) { // first back to what was recognized, then out
                for (auto &piece : pieces_) {
                    piece.chosen = 0;
                }
                focus_ = Whole;
                draw();
            } else {
                cancel();
            }
            return take();
        }
        if (state_ == State::Confirming && revise(event.key())) {
            return take();
        }
        if (state_ == State::Confirming &&
            (event.key().check(FcitxKey_space) || event.key().check(FcitxKey_Return) ||
             event.key().check(FcitxKey_KP_Enter) || event.key().check(FcitxKey_1))) {
            const auto text = sentence();
            settle("accept", text);
            clear();
            box->commitString(text);
            return take();
        }
        if (state_ == State::Confirming && !*allWords_ && harmless(event.key())) {
            return take(); // keep the long candidate on screen
        }
        cancel(); // the user went on typing; the key itself still does its normal work
    }

    // Navigation and editing keys that must not dismiss a long candidate.
    static bool harmless(const Key &key) {
        const int digit = key.digit();
        return key.check(FcitxKey_Up) || key.check(FcitxKey_Down) ||
               key.check(FcitxKey_Home) || key.check(FcitxKey_End) ||
               key.check(FcitxKey_Page_Up) || key.check(FcitxKey_Page_Down) ||
               key.check(FcitxKey_BackSpace) || key.check(FcitxKey_Delete) ||
               (digit >= 1 && digit <= 9);
    }

    // Left and right walk through the words, up and down or a number replace the current one,
    // backspace drops it. Returns whether the key was meant for this.
    bool revise(const Key &key) {
        const bool left = key.check(FcitxKey_Left), right = key.check(FcitxKey_Right);
        if (left || right) {
            move(left ? -1 : 1);
            return true; // moving the application's cursor now would only confuse
        }
        if (focus_ == Whole) {
            return false;
        }
        auto &piece = pieces_[focus_];
        const int size = static_cast<int>(piece.options.size());
        const int digit = key.digit();
        if (key.check(FcitxKey_Up)) {
            piece.chosen = std::max(piece.chosen - 1, 0);
        } else if (key.check(FcitxKey_Down)) {
            piece.chosen = std::min(piece.chosen + 1, size - 1);
        } else if (key.check(FcitxKey_BackSpace)) {
            piece.chosen = piece.chosen == Dropped ? 0 : Dropped;
        } else if (digit >= 1 && digit <= 9) {
            if (digit <= size) {
                piece.chosen = digit - 1;
            }
        } else {
            return false;
        }
        draw(false); // same options, only the selection changed
        return true;
    }

    void move(int step) {
        // final is immediately confirmable, but it is never a single deletable word.
        if (pieces_.empty()) {
            pendingStep_ = step;
            return;
        }
        const int size = static_cast<int>(pieces_.size());
        int next = focus_ == Whole ? (step < 0 ? size - 1 : 0) : focus_ + step;
        while (next >= 0 && next < size && !pieces_[next].word(*allWords_)) {
            next += step;
        }
        if (next >= 0 && next < size) {
            focus_ = next;
            draw();
        }
    }

    static bool canListen(InputContext *box) {
        const auto flags = box->capabilityFlags();
        return box->hasFocus() && !flags.test(CapabilityFlag::Password) &&
               !flags.test(CapabilityFlag::Sensitive) && !flags.test(CapabilityFlag::Disable) &&
               box->inputPanel().empty(); // never disturb unfinished pinyin
    }

    void listen(InputContext *box) {
        box_ = box->watch();
        state_ = State::Recording;
        ++id_;
        if (!startCore()) {
            return fail("语音核心无法启动");
        }
        send("start");
    }

    void settle(const char *verb, const std::string &text = "") {
        if (!config_.recordings->empty() && box_.get()) {
            saveBox_ = box_.get()->watch(); // save_error can arrive after clear()
        }
        send(verb, text);
    }

    // Ends the session without putting any text into the application.
    void cancel() {
        if (state_ == State::Idle) {
            return;
        }
        if (state_ == State::Recording || state_ == State::Recognizing) {
            send("cancel");
        } else if (state_ == State::Confirming) {
            settle("reject");
        }
        clear();
    }

    void clear() {
        state_ = State::Idle;
        pieces_.clear();
        final_.clear();
        pendingStep_ = 0;
        allWords_.reset();
        focus_ = Whole;
        if (auto *box = box_.get()) {
            box->inputPanel().reset();
            box->updateUserInterface(UserInterfaceComponent::InputPanel);
        }
        box_.unwatch();
    }

    void show(const std::string &line) {
        auto *box = box_.get();
        box->inputPanel().reset();
        box->inputPanel().setAuxUp(Text(line));
        box->updateUserInterface(UserInterfaceComponent::InputPanel);
    }

    // The message stays until the next key press or focus change.
    void fail(const std::string &reason) {
        if (!box_.get()) {
            return;
        }
        state_ = State::Failed;
        show(reason);
    }

    void message(std::string_view line) {
        const auto first = line.find('\t');
        const auto second = line.find('\t', first + 1);
        if (first == line.npos || second == line.npos) {
            return;
        }
        const auto kind = line.substr(0, first);
        const auto id = line.substr(first + 1, second - first - 1);
        if (kind == "save_error") {
            auto *box = saveBox_.get();
            if (state_ == State::Idle && id == std::to_string(id_) && box && canListen(box)) {
                box_ = box->watch();
                fail("录音保存失败"); // never display paths or other private details from the core
            }
            return;
        }
        if (kind == "choices") {
            if (state_ == State::Confirming && id == std::to_string(id_) && pieces_.empty()) {
                pieces_ = split(line.substr(second + 1));
                if (pendingStep_) {
                    move(pendingStep_);
                    pendingStep_ = 0;
                }
            }
            return;
        }
        const bool waiting = state_ == State::Recording || state_ == State::Recognizing;
        if (!waiting || !box_.get() || (id != std::to_string(id_) && id != "0")) {
            return;
        }
        const std::string text(line.substr(second + 1));
        if (kind == "recording") {
            show("正在听…"); // only now is the microphone really open
        } else if (kind == "partial") {
            show(text);
        } else if (kind == "error") {
            fail("语音输入失败：" + text);
        } else if (kind == "editable" && id != "0" && (text == "0" || text == "1")) {
            allWords_ = text == "1";
        } else if (kind == "final") {
            if (text.empty()) {
                return cancel();
            }
            confirm(text);
        }
    }

    void confirm(const std::string &text) {
        state_ = State::Confirming;
        if (!allWords_.has_value()) {
            allWords_ = utf8::length(text) <= AllWordsLimit;
        }
        final_ = text;
        focus_ = Whole;
        draw();
    }

    static std::vector<Piece> split(std::string_view fields) {
        std::vector<Piece> pieces(1, Piece{{""}});
        for (const char c : fields) {
            if (c == '\t') {
                pieces.push_back(Piece{{""}});
            } else if (c == '\x1f') {
                pieces.back().options.emplace_back();
            } else {
                pieces.back().options.back() += c;
            }
        }
        return pieces;
    }

    std::string sentence(bool mark = false) const {
        if (focus_ == Whole) {
            return final_;
        }
        std::string all;
        for (int i = 0; i < static_cast<int>(pieces_.size()); ++i) {
            const bool here = mark && i == focus_;
            all += (here ? "〔" : "") + pieces_[i].text() + (here ? "〕" : "");
        }
        return all;
    }

    // Either the whole sentence as the only candidate, or the sentence with the current word
    // marked above that word's replacements.
    void draw(bool optionsChanged = true) {
        auto *box = box_.get();
        auto &panel = box->inputPanel();
        auto *list = dynamic_cast<CommonCandidateList *>(panel.candidateList().get());
        if (!list) {
            auto menu = std::make_unique<CommonCandidateList>();
            list = menu.get();
            list->setPageSize(9);
            list->setLayoutHint(CandidateLayoutHint::Horizontal);
            list->setSelectionKey(Key::keyListFromString("1 2 3 4 5 6 7 8 9"));
            panel.setCandidateList(std::move(menu));
            optionsChanged = true;
        }
        if (optionsChanged) {
            list->clear();
            if (focus_ == Whole) {
                list->append<DisplayOnlyCandidateWord>(Text(sentence()));
            } else {
                for (const auto &option : pieces_[focus_].options) {
                    list->append<DisplayOnlyCandidateWord>(Text(option));
                }
            }
        }
        list->setGlobalCursorIndex(focus_ == Whole ? 0 : pieces_[focus_].chosen);
        panel.setAuxUp(focus_ == Whole ? Text() : Text(sentence(true)));
        box->updateUserInterface(UserInterfaceComponent::InputPanel);
    }

    bool startCore() {
        if (core_ > 0) {
            return true;
        }
        stopCore();
        int pair[2];
        if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, pair) != 0) {
            return false;
        }
        std::vector<std::string> args{*config_.core, "--model", *config_.model};
        const auto &paths = StandardPaths::global();
        const auto rime = paths.userDirectory(StandardPathsType::PkgData) / "rime";
        args.insert(args.end(), {"--rime", config_.rime->empty() ? rime.string() : *config_.rime});
        if (!config_.recordings->empty()) {
            args.insert(args.end(), {"--keep", *config_.recordings});
        }
        std::vector<char *> argv;
        for (auto &arg : args) {
            argv.push_back(arg.data());
        }
        argv.push_back(nullptr);
        posix_spawn_file_actions_t files;
        posix_spawn_file_actions_init(&files);
        posix_spawn_file_actions_adddup2(&files, pair[1], STDIN_FILENO);
        posix_spawn_file_actions_adddup2(&files, pair[1], STDOUT_FILENO);
        // Libraries write what they please there; nothing about speech may end up in a log.
        posix_spawn_file_actions_addopen(&files, STDERR_FILENO, "/dev/null", O_WRONLY, 0);
        const int error = posix_spawn(&core_, argv[0], &files, nullptr, argv.data(), environ);
        posix_spawn_file_actions_destroy(&files);
        close(pair[1]);
        socket_.give(pair[0]);
        if (error != 0) {
            FCITX_ERROR() << "voice core did not start, error " << error;
            core_ = -1;
            socket_.reset();
            return false;
        }
        fcntl(pair[0], F_SETFL, O_NONBLOCK);
        input_.clear();
        reader_ = instance_->eventLoop().addIOEvent(
            pair[0], {IOEventFlag::In, IOEventFlag::Hup, IOEventFlag::Err},
            [this](EventSourceIO *, int, IOEventFlags) {
                read();
                return true;
            });
        return true;
    }

    void read() {
        char buffer[4096];
        ssize_t size;
        while ((size = ::read(socket_.fd(), buffer, sizeof buffer)) > 0) {
            input_.append(buffer, size);
        }
        const bool closed = size == 0 || (errno != EAGAIN && errno != EINTR);
        for (size_t end; (end = input_.find('\n')) != input_.npos;) {
            const auto line = input_.substr(0, end);
            input_.erase(0, end + 1);
            message(line);
        }
        if (closed) {
            reader_->setEnabled(false); // freed by the next startCore(), not inside its own callback
            // Goes to the Fcitx log on this machine: a status number, nothing that was said.
            FCITX_ERROR() << "voice core closed its output, wait status " << killCore();
            if (state_ == State::Recording || state_ == State::Recognizing) {
                fail("语音核心已退出，再按一次会重新启动");
            }
        }
    }

    void send(const char *verb, const std::string &text = "") {
        if (!socket_.isValid()) {
            return;
        }
        const auto line = std::string(verb) + '\t' + std::to_string(id_) + (text.empty() ? "" : '\t' + text) + '\n';
        // A dead core is noticed and reported by read().
        [[maybe_unused]] auto sent = ::send(socket_.fd(), line.data(), line.size(), MSG_NOSIGNAL);
    }

    void stopCore() {
        saveBox_.unwatch();
        reader_.reset();
        socket_.reset();
        killCore();
    }

    // The raw wait status: 9 when this ended it, otherwise how it had already ended by itself.
    int killCore() {
        int status = 0;
        if (core_ > 0) {
            kill(core_, SIGKILL);
            while (waitpid(core_, &status, 0) < 0 && errno == EINTR) {}
            core_ = -1;
        }
        return status;
    }

    Instance *instance_;
    VoiceConfig config_;
    std::vector<std::unique_ptr<HandlerTableEntry<EventHandler>>> watchers_;
    State state_ = State::Idle;
    TrackableObjectReference<InputContext> box_;
    TrackableObjectReference<InputContext> saveBox_;
    std::vector<int> held_;
    int recordingKey_ = 0;
    std::vector<Piece> pieces_;
    std::string final_;
    std::optional<bool> allWords_;
    int pendingStep_ = 0;
    int focus_ = Whole;
    uint64_t id_ = 0; // tells this session's answers from those of an earlier one
    pid_t core_ = -1;
    UnixFD socket_;
    std::unique_ptr<EventSourceIO> reader_;
    std::string input_;
};

class VoiceFactory : public AddonFactory {
    AddonInstance *create(AddonManager *manager) override { return new Voice(manager->instance()); }
};
} // namespace

FCITX_ADDON_FACTORY_V2(rimeflowvoice, VoiceFactory)
