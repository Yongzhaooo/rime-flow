package net.rimeflow.check;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.Activity;
import android.app.Instrumentation;
import android.app.UiAutomation;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Rect;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.os.PersistableBundle;
import android.os.SystemClock;
import android.provider.MediaStore;
import android.text.InputType;
import android.view.InputDevice;
import android.view.MotionEvent;
import android.view.WindowInsets;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.TimeoutException;

/** A separate consumer of the installed IME. No test hooks or signing key in the keyboard. */
public final class KeyboardCheck extends Instrumentation {
    public static final class Editor extends Activity {
        EditText field;
        String cutBehavior = "native";
        volatile int handled;
        volatile String awaitingDraw;
        volatile long drawnAt;

        @Override public void onCreate(Bundle state) {
            super.onCreate(state);
            field = new EditText(this) {
                @Override protected void onDraw(android.graphics.Canvas canvas) {
                    super.onDraw(canvas);
                    String expected = awaitingDraw;
                    if (expected != null && expected.contentEquals(getText())
                            && android.view.inputmethod.BaseInputConnection.getComposingSpanStart(getText()) < 0) {
                        awaitingDraw = null;
                        drawnAt = SystemClock.uptimeMillis();
                    }
                }

                @Override public boolean onTextContextMenuItem(int id) {
                    if (id != android.R.id.cut && id != android.R.id.copy) return super.onTextContextMenuItem(id);
                    boolean result;
                    if (id == android.R.id.copy || cutBehavior.equals("native")) {
                        result = super.onTextContextMenuItem(id);
                    } else {
                        if (!cutBehavior.equals("reject")) {
                            String selected = getText().subSequence(getSelectionStart(), getSelectionEnd()).toString();
                            getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("CI", selected));
                            if (cutBehavior.equals("moved")) setSelection(3, 5);
                        }
                        result = true;
                    }
                    handled++;
                    return result;
                }
            };
            field.setInputType(InputType.TYPE_CLASS_TEXT);
            field.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            setContentView(field);
            field.requestFocus();
        }

        @Override public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (focused) field.getWindowInsetsController().show(WindowInsets.Type.ime());
        }
    }

    private UiAutomation ui;
    private volatile Editor editor;
    private String actual;
    private int selectionStart, selectionEnd;
    private int measuredHeight;
    private static final String FLOW = "io.github.yongzhaooo.rimeflow";
    private String mode;
    private long benchmarkDeadline;
    private boolean photoBorder;
    private final List<String> passed = new ArrayList<>();

    @Override public void callActivityOnResume(Activity activity) {
        super.callActivityOnResume(activity);
        // A fresh system image may recreate the editor while the first dictionary builds.
        if (activity instanceof Editor) editor = (Editor) activity;
    }

    @Override public void onCreate(Bundle args) {
        super.onCreate(args);
        mode = args.getString("mode");
        photoBorder = "on".equals(args.getString("border"));
        start();
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            ui = getUiAutomation();
            AccessibilityServiceInfo info = ui.getServiceInfo();
            info.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS
                    | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
            ui.setServiceInfo(info);
            if (mode.startsWith("privacy-")) {
                result.putString("checks", ClipboardPrivacy.run(getTargetContext(), mode.substring(8)));
                result.putString("result", "FLOW_OK");
                finish(Activity.RESULT_OK, result);
                return;
            }
            if (mode.startsWith("settings-")) {
                voiceSwitch(false);
                SettingsCheck.run(ui, mode);
                if (!mode.equals("settings-default")) goHome();
                result.putString("checks", mode);
                result.putString("result", "FLOW_OK");
                finish(Activity.RESULT_OK, result);
                return;
            }
            if (mode.equals("voice-on") || mode.equals("voice-off")) {
                boolean enable = mode.equals("voice-on");
                voiceSwitch(!enable);
                clickSetting("离线语音");
                voiceSwitch(enable);
                result.putString("result", "FLOW_OK");
                finish(Activity.RESULT_OK, result);
                return;
            }
            if (mode.equals("border-off") || mode.equals("legacy")) disableBorder();
            if (mode.equals("upgraded")) {
                voiceSwitch(false);
                goHome();
            }
            long launch = SystemClock.uptimeMillis();
            startActivitySync(new Intent(getTargetContext(), Editor.class)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            awaitEditorFocus();
            if (!mode.equals("benchmark")) awaitKeyboard();
            if (mode.equals("mic-cancel")) {
                // Opt-in physical-device check only. No audio, preview or screenshots are saved.
                key("分词");
                ui.waitForIdle(500, 5000);
                tapTool("Voice input", "语音输入");
                key("正在听");
                tap("取消");
                key("分词");
                ui.waitForIdle(500, 5000);
                runOnMainSync(() -> selectionStart = editor.field.length());
                if (selectionStart != 0) throw new AssertionError("Cancelled voice committed text");
                passed.add("microphone opened, cancel left the editor empty");
            } else if (mode.equals("voice-speak") || mode.equals("landscape-voice")) {
                dictation();
            } else if (mode.equals("benchmark")) {
                benchmark(result, launch);
            } else if (mode.startsWith("photo-import-")) {
                importBackground(photoKind());
            } else if (mode.equals("photo-toggle")) {
                openSettings();
                clickSetting("Theme");
                clickSetting("Configure");
                result.putBoolean("border", SettingsCheck.toggleBorder(ui));
                goHome();
            } else if (mode.contains("photo-check-")) {
                key("分词");
                ui.waitForIdle(500, 5000);
                snapshot("keyboard");
                tap("N");
                tap("I");
                tap("你");
                expect("custom theme candidate", "你");
                if (mode.equals("photo-check-checker")) symbols("你");
            } else if (mode.equals("edit")) {
                checkEditing();
            } else if (mode.startsWith("clips-")) {
                clipboard();
            } else if (mode.equals("legacy") || mode.contains("height-") || mode.contains("builtin-")) {
                key("分词");
                ui.waitForIdle(500, 10000);
                snapshot("keyboard");
                tap("N");
                tap("I");
                tap("你");
                expect(mode + " candidate", "你");
            } else {
                exercise();
            }
            if (measuredHeight > 0) result.putInt("height", measuredHeight);
            result.putString("checks", String.join(", ", passed));
            result.putString("result", "FLOW_OK");
            finish(Activity.RESULT_OK, result);
        } catch (Exception | AssertionError failure) {
            if (editor != null && !mode.equals("benchmark") && !mode.equals("mic-cancel")) {
                runOnMainSync(() -> actual = editor.field.getText().toString());
                if (editor.hasWindowFocus()) {
                    Bitmap screen = ui.takeScreenshot();
                    try {
                        saveScreenshot(screen, "keyboard");
                    } catch (IOException e) {
                        result.putString("screenshot", e.toString());
                    } finally {
                        if (screen != null) screen.recycle();
                    }
                }
                result.putString("editor", actual);
            }
            result.putString("failure", failure + "; passed=" + passed);
            finish(Activity.RESULT_CANCELED, result);
        }
    }

    private AccessibilityNodeInfo visible(AccessibilityNodeInfo root, String... labels) {
        for (String label : labels) {
            for (AccessibilityNodeInfo node : root.findAccessibilityNodeInfosByText(label)) {
                if (node.isVisibleToUser() && (label.equalsIgnoreCase(String.valueOf(node.getText()))
                        || label.equalsIgnoreCase(String.valueOf(node.getContentDescription())))) return node;
            }
        }
        return null;
    }

    private void dismissTile(AccessibilityNodeInfo root) {
        if (root == null || !"com.android.systemui".equals(String.valueOf(root.getPackageName()))) return;
        if (visible(root, "Add tile", "添加磁贴", "添加图块", "添加快捷设置块", "添加功能块") == null) return;
        AccessibilityNodeInfo decline = visible(root, "Do not add tile", "Don't add tile", "Don’t add tile",
                "不添加磁贴", "不添加图块", "不添加快捷设置块", "不添加功能块",
                "Don't add", "Don’t add", "不添加", "暂不添加", "Cancel", "取消");
        if (decline != null) decline.performAction(AccessibilityNodeInfo.ACTION_CLICK);
    }

    private void awaitEditorFocus() {
        long deadline = SystemClock.uptimeMillis() + 10000;
        do {
            AccessibilityNodeInfo root = ui.getRootInActiveWindow();
            if (root != null && getTargetContext().getPackageName().equals(String.valueOf(root.getPackageName()))) return;
            dismissTile(root);
            SystemClock.sleep(80);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError("Editor did not regain focus");
    }

    /**
     * After a force stop Android sometimes never starts the keyboard it was asked to show, and
     * only looks again at the next request. Ask again, as a tap on the field would, and say so.
     */
    private void awaitKeyboard() {
        for (int asked = 1; asked <= 4; asked++) {
            long deadline = SystemClock.uptimeMillis() + 4000;
            while (SystemClock.uptimeMillis() < deadline) {
                if (keyboard() != null) {
                    if (asked > 1) passed.add("keyboard requested " + asked + " times");
                    return;
                }
                SystemClock.sleep(80);
            }
            runOnMainSync(() -> editor.getSystemService(android.view.inputmethod.InputMethodManager.class)
                    .showSoftInput(editor.field, 0));
        }
    }

    private AccessibilityNodeInfo setting(String... labels) {
        long deadline = SystemClock.uptimeMillis() + 30000; // hosted emulators can be this slow
        do {
            AccessibilityNodeInfo root = ui.getRootInActiveWindow();
            if (root != null && FLOW.contentEquals(root.getPackageName())) {
                AccessibilityNodeInfo node = visible(root, labels);
                if (node != null) return node;
            } else {
                dismissTile(root);
            }
            SystemClock.sleep(80);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError("Missing setting: " + String.join(" / ", labels));
    }

    private void clickSetting(String... labels) {
        AccessibilityNodeInfo node = setting(labels);
        while (node != null && !node.isClickable()) node = node.getParent();
        if (node == null || !node.performAction(AccessibilityNodeInfo.ACTION_CLICK)) {
            throw new AssertionError("Cannot click " + labels[0]);
        }
    }

    private AccessibilityNodeInfo checkable(AccessibilityNodeInfo node) {
        if (node == null || node.isCheckable()) return node;
        for (int i = 0; i < node.getChildCount(); i++) {
            AccessibilityNodeInfo child = checkable(node.getChild(i));
            if (child != null) return child;
        }
        return null;
    }

    private void voiceSwitch(boolean enabled) {
        long deadline = SystemClock.uptimeMillis() + 10000;
        do {
            AccessibilityNodeInfo row = setting("离线语音");
            while (row != null && !row.isClickable()) row = row.getParent();
            AccessibilityNodeInfo toggle = checkable(row);
            if (toggle != null && toggle.isVisibleToUser() && toggle.isChecked() == enabled) return;
            SystemClock.sleep(80);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError("Expected offline voice enabled=" + enabled);
    }

    private void settingsPage(String[] page, String[][] items, String... forbidden) throws TimeoutException {
        clickSetting(page);
        for (String[] labels : items) setting(labels);
        AccessibilityNodeInfo root = ui.getRootInActiveWindow();
        if (root == null || visible(root, forbidden) != null) throw new AssertionError("Unexpected option in " + page[0]);
        if (!ui.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)) {
            throw new AssertionError("Cannot leave " + page[0]);
        }
        voiceSwitch(false);
    }

    private void disableBorder() throws TimeoutException {
        clickSetting("OK", "确定");
        setting("离线语音");
        setting("启用");
        clickSetting("暂不启用");
        clickSetting("I don't need it", "我不需要");
        if (!mode.equals("legacy")) verifySettings();
        clickSetting("Theme", "主题");
        setting("New theme", "新增主题");
        clickSetting("Configure", "配置");
        setting("Enable key border", "启用按键边框");
        if (!mode.equals("legacy") && visible(ui.getRootInActiveWindow(), "Enable stroke for key border", "启用按键边框描边") != null) {
            throw new AssertionError("Unexpected border stroke option");
        }
        clickSetting("Enable key border", "启用按键边框");
        ui.waitForIdle(250, 5000);
        goHome();
    }

    private String photoKind() {
        String kind = mode.substring(mode.lastIndexOf('-') + 1);
        if (!kind.equals("checker") && !kind.equals("light") && !kind.equals("dark")) {
            throw new AssertionError("Unknown photo: " + kind);
        }
        return kind;
    }

    private void openSettings() {
        Intent main = new Intent().setClassName(FLOW, "org.fcitx.fcitx5.android.ui.main.MainActivity")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        editor.startActivity(main);
    }

    private void importBackground(String kind) throws Exception {
        Bitmap image = Bitmap.createBitmap(640, 480, Bitmap.Config.ARGB_8888);
        android.graphics.Canvas canvas = new android.graphics.Canvas(image);
        android.graphics.Paint ink = new android.graphics.Paint();
        canvas.drawColor(kind.equals("dark") ? Color.BLACK : Color.WHITE);
        if (kind.equals("checker")) {
            for (int y = 0; y < image.getHeight(); y += 40) {
                for (int x = y % 80; x < image.getWidth(); x += 80) {
                    canvas.drawRect(x, y, x + 40, y + 40, ink);
                }
            }
        }
        if (MediaStore.Images.Media.insertImage(editor.getContentResolver(), image, "Flow-" + kind, "CI") == null) {
            throw new AssertionError("Cannot create local background");
        }
        image.recycle();
        openSettings();
        clickSetting("Theme");
        clickSetting("New theme");
        long deadline = SystemClock.uptimeMillis() + 10000;
        boolean picked = false;
        while (!picked && SystemClock.uptimeMillis() < deadline) {
            AccessibilityNodeInfo root = ui.getRootInActiveWindow();
            if (root != null && String.valueOf(root.getPackageName()).contains("providers.media")) {
                // The disposable AVD's system picker shows newest first, left to right.
                Rect newest = null;
                for (AccessibilityNodeInfo node : root.findAccessibilityNodeInfosByText("Photo taken")) {
                    if (!node.isVisibleToUser()) continue;
                    Rect tile = bounds(node);
                    if (!tile.isEmpty() && (newest == null || tile.top < newest.top
                            || (tile.top == newest.top && tile.left < newest.left))) newest = tile;
                }
                if (newest != null) {
                    tap(newest);
                    picked = true;
                }
            }
            if (!picked) SystemClock.sleep(80);
        }
        if (!picked) throw new AssertionError("Synthetic " + kind + " missing from photo picker");
        // A tap while the picture is still loading does nothing, so repeat it until it works.
        long cropUntil = SystemClock.uptimeMillis() + 30000;
        while (visible(setting("Save", "Crop"), "Crop") != null) {
            if (SystemClock.uptimeMillis() > cropUntil) throw new AssertionError("Crop did not finish");
            clickSetting("Crop");
            SystemClock.sleep(1000);
        }
        clickSetting("Save");
        if (kind.equals("checker")) clickSetting("Disable it");
        setting("New theme");
        ui.waitForIdle(300, 5000);
        goHome();
    }

    private void verifySettings() throws TimeoutException {
        voiceSwitch(false);
        if (visible(ui.getRootInActiveWindow(), "Global Options", "全局选项", "Plugins", "插件") != null) {
            throw new AssertionError("Unfiltered settings on home screen");
        }
        settingsPage(new String[]{"Virtual Keyboard", "虚拟键盘"}, new String[][]{
                {"Haptic feedback on keypress", "按键时振动"}, {"Keyboard height", "键盘高度"}},
                "Show voice input button", "显示语音输入按钮");
        settingsPage(new String[]{"Advanced", "高级"}, new String[][]{
                {"Popup on key press", "按键时弹出显示字符"},
                {"Swipe on space key to move cursor", "划动空格键以移动光标"}},
                "Ignore system cursor position", "忽略系统光标位置");
        settingsPage(new String[]{"Clipboard", "剪贴板"}, new String[][]{
                {"Clipboard listening", "记录剪贴板历史"}, {"Show clipboard suggestions", "显示剪贴板提示"}},
                "Clipboard history limit", "剪贴板历史记录上限");
        passed.add("offline voice declined and settings filtered");
    }

    private void goHome() throws TimeoutException {
        if (!ui.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_HOME)) {
            throw new AssertionError("Home action rejected");
        }
        long until = SystemClock.uptimeMillis() + 5000;
        do {
            AccessibilityNodeInfo root = ui.getRootInActiveWindow();
            if (root != null && !FLOW.contentEquals(root.getPackageName())
                    && !"com.android.systemui".contentEquals(root.getPackageName())) {
                // ColorOS can finish a pending Home transition after the editor starts.
                ui.waitForIdle(500, 5000);
                return;
            }
            dismissTile(root);
            SystemClock.sleep(80);
        } while (SystemClock.uptimeMillis() < until);
        throw new AssertionError("Settings did not release focus");
    }

    private AccessibilityNodeInfo keyboard() {
        for (AccessibilityWindowInfo window : ui.getWindows()) {
            if (window.getType() != AccessibilityWindowInfo.TYPE_INPUT_METHOD) continue;
            AccessibilityNodeInfo root = window.getRoot();
            if (root != null && FLOW.contentEquals(root.getPackageName())) {
                return root;
            }
        }
        return null;
    }

    // The IME is a different window from the focused editor. Resolve each target again
    // after a layout change; a display width or a key's position in a row isn't a locator.
    private Rect key(String label) {
        long deadline = SystemClock.uptimeMillis() + 20000;
        if (mode.equals("benchmark")) deadline = Math.min(deadline, benchmarkDeadline);
        do {
            AccessibilityNodeInfo root = keyboard();
            if (root != null) {
                List<AccessibilityNodeInfo> nodes = label.startsWith("#")
                        ? root.findAccessibilityNodeInfosByViewId(FLOW + ":id/" + label.substring(1))
                        : root.findAccessibilityNodeInfosByText(label);
                for (AccessibilityNodeInfo node : nodes) {
                    if (!node.isVisibleToUser()) continue;
                    if (!label.startsWith("#") && !label.equals(String.valueOf(node.getText()))
                            && !label.equals(String.valueOf(node.getContentDescription()))) continue;
                    Rect bounds = new Rect();
                    node.getBoundsInScreen(bounds);
                    if (!bounds.isEmpty()) return bounds;
                }
            }
            SystemClock.sleep(mode.equals("benchmark") ? 4 : 80);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError("Missing IME key: " + label);
    }

    private void event(long start, int action, int x, int y) {
        MotionEvent e = MotionEvent.obtain(start, SystemClock.uptimeMillis(), action, x, y, 0);
        e.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        boolean sent = ui.injectInputEvent(e, true);
        e.recycle();
        if (!sent) throw new AssertionError("Touch rejected");
    }

    private void tap(String label) {
        tap(key(label));
    }

    private void tap(Rect r) {
        long start = SystemClock.uptimeMillis();
        event(start, MotionEvent.ACTION_DOWN, r.centerX(), r.centerY());
        event(start, MotionEvent.ACTION_UP, r.centerX(), r.centerY());
    }

    private void expect(String step, String text) {
        long deadline = SystemClock.uptimeMillis() + 5000;
        do {
            runOnMainSync(() -> {
                actual = editor.field.getText().toString();
                selectionStart = editor.field.getSelectionStart();
                selectionEnd = editor.field.getSelectionEnd();
            });
            if (text.equals(actual) && selectionStart == text.length() && selectionEnd == text.length()) {
                passed.add(step);
                return;
            }
            SystemClock.sleep(50);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError(step + ": expected <" + text + "> got <" + actual
                + "> selection=" + selectionStart + ".." + selectionEnd);
    }

    // Only the external runner can arrange a cold IME process. Each invocation measures
    // one editor launch, then repeated real touches on the same installed keyboard.
    private void benchmark(Bundle result, long launch) throws TimeoutException {
        benchmarkDeadline = launch + 120000;
        key("分词");
        report(result, "startup", new ArrayList<>(List.of(SystemClock.uptimeMillis() - launch)));
        // Accessibility sees the keys before the IME has finished sliding into place.
        ui.waitForIdle(500, 5000);
        StringBuilder committed = new StringBuilder();
        for (String[] sample : new String[][]{
                {"short", "NIHAO", "你好"}, {"mixed", "BANGWOCHECKYIXIA", "帮我 check 一下"}}) {
            List<Long> keys = new ArrayList<>(), confirms = new ArrayList<>();
            String input = sample[1], sentence = sample[2];
            for (int round = 0; round < 10; round++) {
                for (int i = 0; i < input.length(); i++) {
                    Rect letter = key(input.substring(i, i + 1));
                    String previous = candidateRow();
                    long start = SystemClock.uptimeMillis();
                    tap(letter);
                    long until = Math.min(benchmarkDeadline, start + 3000);
                    while (true) {
                        if (SystemClock.uptimeMillis() >= until) {
                            throw new AssertionError(sample[0] + " candidate timeout, round " + (round + 1)
                                    + ", key " + (i + 1) + ", empty=" + candidateRow().isEmpty());
                        }
                        String row = candidateRow();
                        if (!row.isEmpty() && !row.equals(previous)
                                && (i + 1 < input.length() || row.startsWith(sentence + '\n'))) break;
                        SystemClock.sleep(4);
                    }
                    keys.add(SystemClock.uptimeMillis() - start);
                }
                Rect space = key("#button_space");
                editor.drawnAt = 0;
                editor.awaitingDraw = committed.append(sentence).toString();
                long start = SystemClock.uptimeMillis();
                tap(space);
                long until = Math.min(benchmarkDeadline, start + 3000);
                while (editor.drawnAt == 0 && SystemClock.uptimeMillis() < until) SystemClock.sleep(4);
                if (editor.drawnAt == 0) throw new AssertionError(sample[0] + " commit draw timeout");
                confirms.add(editor.drawnAt - start);
            }
            report(result, sample[0] + "_candidate", keys);
            report(result, sample[0] + "_confirm", confirms);
        }
    }

    private String committed = "";

    /**
     * Holds space while run.sh plays the synthetic sentence into the emulated microphone. On a host
     * with few CPUs the emulator's sound card can stop delivering a stream for good; the audio HAL
     * then reports read errors and hands every app silence. Only that report allows another try.
     */
    private long hold(Rect space) throws TimeoutException {
        for (int stalls = 0; ; ) {
            String opened = String.format(java.util.Locale.ROOT, "%.3f", System.currentTimeMillis() / 1000.0);
            long start = SystemClock.uptimeMillis();
            event(start, MotionEvent.ACTION_DOWN, space.centerX(), space.centerY());
            key("正在听，上滑取消");
            android.util.Log.i("FlowMic", "speak");
            long deadline = SystemClock.uptimeMillis() + 20000;
            long check = SystemClock.uptimeMillis() + 1000;
            boolean stalled = false;
            while (!stalled && !heard("window")) { // the preview shows the last letters
                if (SystemClock.uptimeMillis() > deadline) throw new AssertionError("Nothing was heard");
                if (SystemClock.uptimeMillis() > check) {
                    stalled = microphoneStalled(opened);
                    check = SystemClock.uptimeMillis() + 1000;
                }
                SystemClock.sleep(80);
            }
            if (!stalled) {
                SystemClock.sleep(300);
                return start;
            }
            // Sliding up is how a person cancels; it inserts nothing.
            int above = space.centerY() - 3 * space.height();
            event(start, MotionEvent.ACTION_MOVE, space.centerX(), above);
            event(start, MotionEvent.ACTION_UP, space.centerX(), above);
            if (++stalls == 5) throw new AssertionError("The emulated microphone stalled " + stalls + " times");
            SystemClock.sleep(1500);
            expect("emulated microphone stalled, holding again", committed);
        }
    }

    /** Several failed reads, each about 0.1 s, since the given time in seconds. */
    private boolean microphoneStalled(String since) {
        return shell("logcat -d -v raw -T " + since + " *:W").split("pcm_readi failed", -1).length > 5;
    }

    private String shell(String command) {
        try (java.util.Scanner output = new java.util.Scanner(new ParcelFileDescriptor.AutoCloseInputStream(
                ui.executeShellCommand(command)), "UTF-8").useDelimiter("\\A")) {
            return output.hasNext() ? output.next() : "";
        }
    }

    private boolean heard(String word) {
        AccessibilityNodeInfo root = keyboard();
        if (root == null) return false;
        for (AccessibilityNodeInfo node : root.findAccessibilityNodeInfosByText("正在听 · ")) {
            if (String.valueOf(node.getText()).contains(word)) return true;
        }
        return false;
    }

    /** The sentence arrives by itself, exactly once and behind what was there. */
    private void inserted(String step) throws TimeoutException {
        long deadline = SystemClock.uptimeMillis() + 5000;
        do {
            runOnMainSync(() -> actual = editor.field.getText().toString());
            if (actual.length() > committed.length()) break;
            SystemClock.sleep(20);
        } while (SystemClock.uptimeMillis() < deadline);
        SystemClock.sleep(1000); // time for a second copy to show up
        runOnMainSync(() -> actual = editor.field.getText().toString());
        // The emulated microphone drops samples, so the start of the sentence varies. What is
        // recognized is checked by NativeVoice.java, this is about where it ends up.
        String added = actual.startsWith(committed) ? actual.substring(committed.length()) : "";
        if (!added.contains("open the window") || added.indexOf("window") != added.lastIndexOf("window")
                || !Character.isLetter(added.charAt(0))) {
            throw new AssertionError(step + ": <" + committed + "> became <" + actual + ">");
        }
        committed = actual;
        expect(step, committed);
    }

    /** Letting go inserts the sentence without another tap; everything else inserts nothing. */
    private void dictation() throws TimeoutException {
        ui.waitForIdle(500, 10000);
        Rect space = key("#button_space"), letter = key("Q");
        long start = hold(space);
        expect("nothing inserted while speaking", committed);
        event(start, MotionEvent.ACTION_UP, space.centerX(), space.centerY());
        inserted("letting go inserts the sentence once");
        if (!space.equals(key("#button_space")) || !letter.equals(key("Q"))) throw new AssertionError("Keys moved");
        if (mode.startsWith("landscape")) return;

        start = hold(space);
        event(start, MotionEvent.ACTION_UP, space.centerX(), space.centerY());
        tap(space);
        inserted("a hasty space does not land before the sentence");

        start = hold(space);
        event(start, MotionEvent.ACTION_MOVE, space.centerX(), letter.centerY());
        event(start, MotionEvent.ACTION_UP, space.centerX(), letter.centerY());
        SystemClock.sleep(1500);
        expect("sliding up inserts nothing", committed);

        start = hold(space);
        inputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        event(start, MotionEvent.ACTION_UP, space.centerX(), space.centerY());
        SystemClock.sleep(1500);
        expect("a password field drops the sentence", committed);
        start = SystemClock.uptimeMillis();
        event(start, MotionEvent.ACTION_DOWN, space.centerX(), space.centerY());
        SystemClock.sleep(1500);
        if (visible(keyboard(), "正在听，上滑取消", "正在准备麦克风…") != null) throw new AssertionError("Recording a password");
        event(start, MotionEvent.ACTION_UP, space.centerX(), space.centerY());
        inputType(InputType.TYPE_CLASS_TEXT);
        // The keyboard drops a recording when its input restarts, which a slow host can delay.
        long deadline = SystemClock.uptimeMillis() + 10000;
        while (!shell("dumpsys input_method").matches("(?s).*mInputEditorInfo:\\s+inputType=0x1 .*")) {
            if (SystemClock.uptimeMillis() > deadline) throw new AssertionError("Keyboard kept the password field");
            SystemClock.sleep(80);
        }
        ui.waitForIdle(500, 5000);

        start = hold(space);
        goHome();
        event(start, MotionEvent.ACTION_CANCEL, space.centerX(), space.centerY());
        // The same editor comes back with its text.
        getTargetContext().startActivity(new Intent(getTargetContext(), Editor.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        awaitEditorFocus();
        key("分词");
        expect("leaving the window drops the sentence", committed);
    }

    private void inputType(int type) {
        runOnMainSync(() -> {
            editor.field.setInputType(type);
            editor.field.setSelection(editor.field.length()); // changing the type moved it
            editor.getSystemService(android.view.inputmethod.InputMethodManager.class).restartInput(editor.field);
        });
    }

    private String candidateRow() {
        AccessibilityNodeInfo root = keyboard();
        if (root == null) return "";
        StringBuilder row = new StringBuilder();
        for (AccessibilityNodeInfo list : root.findAccessibilityNodeInfosByViewId(FLOW + ":id/candidate_view")) {
            if (list.isVisibleToUser()) appendVisibleText(list, row);
        }
        return row.toString(); // used only for change detection, never logged
    }

    private void appendVisibleText(AccessibilityNodeInfo node, StringBuilder row) {
        if (node == null || !node.isVisibleToUser()) return;
        if (node.getText() != null) row.append(node.getText()).append('\n');
        for (int i = 0; i < node.getChildCount(); i++) appendVisibleText(node.getChild(i), row);
    }

    private void report(Bundle result, String metric, List<Long> values) {
        values.sort(null);
        int n = values.size();
        result.putString(metric, "n=" + n + " p50_ms=" + values.get((n - 1) / 2)
                + " p95_ms=" + values.get((95 * n - 1) / 100));
    }

    private void saveScreenshot(Bitmap screen, String name) throws IOException {
        if (screen == null) throw new IOException("No screenshot");
        try (FileOutputStream file = new FileOutputStream(editor.getExternalFilesDir(null) + "/" + name + ".png")) {
            if (!screen.compress(Bitmap.CompressFormat.PNG, 100, file)) throw new IOException(name);
        }
    }

    private void snapshot(String name) throws IOException {
        Bitmap screen = ui.takeScreenshot();
        try {
            saveScreenshot(screen, name);
            if ((screen.getWidth() > screen.getHeight()) != mode.startsWith("landscape")) {
                throw new AssertionError("Unexpected orientation: " + screen.getWidth() + "x" + screen.getHeight());
            }
            passed.add(screen.getWidth() + "x" + screen.getHeight());
            if (mode.contains("height-")) {
                int percent = Integer.parseInt(mode.substring(mode.lastIndexOf('-') + 1));
                int height = key("#keyboard_view").height();
                float density = editor.getResources().getDisplayMetrics().density;
                float row = (key("A").centerY() - key("Q").centerY()) / density;
                // The raw slider range used to overlap the top legend at 10% and
                // place Q under the first candidate at 90%. Verify the usable layout.
                if (row < 40 || key("Q").top < 80 * density || height >= screen.getHeight() * 0.9f) {
                    throw new AssertionError("Unusable height: " + height + ", row dp=" + row);
                }
                measuredHeight = height;
                passed.add("requested " + percent + "%, measured " + height + "px");
            }
            if (mode.contains("photo-check-")) {
                // Sample between keycaps. The default dark photo filter dims even a white image.
                Rect q = key("Q");
                Rect a = key("A");
                Rect z = key("Z");
                int left = q.centerX(), right = key("P").centerX();
                float min = 1, max = 0;
                // A single gap can coincide with a filtered checkerboard edge in landscape.
                for (int y : new int[]{(q.bottom + a.top) / 2, (a.bottom + z.top) / 2,
                        (z.bottom + key("符").top) / 2}) {
                    for (int x = left; x < right; x++) {
                        float light = Color.luminance(screen.getPixel(x, y));
                        min = Math.min(min, light);
                        max = Math.max(max, light);
                    }
                }
                String kind = photoKind();
                boolean patterned = max - min >= 0.02f;
                if (patterned != kind.equals("checker") || (kind.equals("light") && min < 0.02f)
                        || (kind.equals("dark") && max >= 0.02f)) {
                    throw new AssertionError("Unexpected " + kind + " photo luminance: " + min + ".." + max);
                }
                // The function key has an opaque accent cap only with borders enabled.
                Rect cap = key("中");
                cap.inset(cap.width() / 4, cap.height() / 4);
                if ((backgroundLight(screen, cap) > 0.15f) != photoBorder) {
                    throw new AssertionError("Unexpected rendered border on " + kind);
                }
                passed.add(kind + " background visible");
            }
            // Detect the near-invisible white-on-light keys even when accessibility can tap them.
            // Use the glyph's actual bounds, not a reference screen or whole-key screenshot.
            for (String label : new String[]{"分词", "符", "123", "中", "#button_backspace"}) {
                Rect box = key(label);
                box.inset(box.width() / 6, box.height() / 6);
                float min = 1, max = 0;
                for (int y = box.top; y < box.bottom; y++) {
                    for (int x = box.left; x < box.right; x++) {
                        float light = Color.luminance(screen.getPixel(x, y));
                        min = Math.min(min, light);
                        max = Math.max(max, light);
                    }
                }
                float contrast = (max + 0.05f) / (min + 0.05f);
                if (contrast < 3) throw new AssertionError(label + " contrast " + contrast + " < 3:1");
                // Without a cap the label and an ordinary letter share the same background.
                if (label.equals("中") && !mode.contains("photo-check-")) {
                    float background = backgroundLight(screen, key("Q"));
                    boolean cap = Math.abs(background - backgroundLight(screen, key(label))) > 0.05f;
                    boolean expectedCap = mode.equals("portrait") || mode.contains("builtin-cap-");
                    if (cap != expectedCap) throw new AssertionError("Unexpected border: " + mode);
                    if ((background < 0.5f) != mode.endsWith("dark")) {
                        throw new AssertionError("Unexpected theme: " + mode);
                    }
                }
            }
            passed.add("function key contrast and border state");
        } finally {
            if (screen != null) screen.recycle();
        }
    }

    // The median ignores the thin strokes of the text on these solid-color themes.
    private float backgroundLight(Bitmap screen, Rect r) {
        float[] values = new float[r.width() * r.height()];
        int i = 0;
        for (int y = r.top; y < r.bottom; y++) {
            for (int x = r.left; x < r.right; x++) values[i++] = Color.luminance(screen.getPixel(x, y));
        }
        java.util.Arrays.sort(values);
        return values[values.length / 2];
    }

    private void letters() throws TimeoutException {
        tap("ABC");
        key("分词");
        ui.waitForIdle(250, 5000);
        key("分词");
    }

    private void openFaces(String neighbor) throws TimeoutException {
        tapTool("Emoji");
        key(neighbor);
        ui.waitForIdle(250, 5000);
        key(neighbor);
    }

    private Rect bounds(AccessibilityNodeInfo node) {
        Rect rect = new Rect();
        node.getBoundsInScreen(rect);
        return rect;
    }

    private void selectFace(String face, String neighbor, boolean recent) throws TimeoutException {
        // Use the same tab a user taps. Smooth scrolling can consume the next touch even
        // when accessibility already reports the final row coordinates on a tablet.
        if (recent) {
            tap("最近使用");
            ui.waitForIdle(350, 5000);
        }
        Rect row = key(neighbor);
        AccessibilityNodeInfo root = keyboard();
        for (AccessibilityNodeInfo node : root.findAccessibilityNodeInfosByText(face)) {
            if (!node.isVisibleToUser() || !face.equals(String.valueOf(node.getText()))) continue;
            Rect box = bounds(node);
            if (box.isEmpty() || box.height() < row.height()) continue;
            // The same face may appear twice. Never let a tap on the ordinary row pass for recent.
            if (recent ? box.bottom <= row.top : box.top <= row.centerY() && row.centerY() < box.bottom) {
                tap(box);
                return;
            }
        }
        throw new AssertionError("Missing " + (recent ? "recent" : "ordinary") + " face row");
    }

    private void noEmoji(String pinyin, String word, int emoji, String prefix) throws TimeoutException {
        for (char c : pinyin.toCharArray()) tap(String.valueOf(c));
        key(word);
        ui.waitForIdle(250, 5000);
        AccessibilityNodeInfo root = keyboard();
        if (root == null || visible(root, word) == null) throw new AssertionError("Missing candidate " + word);
        String forbidden = new String(Character.toChars(emoji));
        for (AccessibilityNodeInfo node : root.findAccessibilityNodeInfosByText(forbidden)) {
            if (node.isVisibleToUser()) throw new AssertionError(word + " suggests " + forbidden);
        }
        tap(word);
        expect(pinyin + " without emoji", prefix + word);
    }

    private String symbols(String prefix) throws IOException, TimeoutException {
        final String[] rail = {"常用逗号", "常用句号", "常用问号", "常用反斜杠", "常用斜杠", "常用波浪号"};
        tap("符");
        tap("1?#");
        key("@");
        ui.waitForIdle(250, 5000);
        Rect[] fixed = new Rect[rail.length];
        for (int i = 0; i < rail.length; i++) {
            fixed[i] = key(rail[i]);
            if (i % 3 > 0 && (fixed[i].centerX() != fixed[i - 1].centerX() || fixed[i].top < fixed[i - 1].bottom)
                    || i >= 3 && (fixed[i].left < fixed[i - 3].right || fixed[i].centerY() != fixed[i - 3].centerY())
                    || fixed[i].right > key("1").left) throw new AssertionError("Common symbols not in two left columns");
        }
        // As easy to hit as the grid beside them. Grid nodes are only as big as their glyphs, so
        // compare the distances between keys.
        int column = key("2").centerX() - key("1").centerX(), row = key("@").centerY() - key("2").centerY();
        int railColumn = fixed[3].centerX() - fixed[0].centerX(), railRow = fixed[1].centerY() - fixed[0].centerY();
        float dp = editor.getResources().getDisplayMetrics().density;
        passed.add("rail pitch " + Math.round(railColumn / dp) + "x" + Math.round(railRow / dp)
                + "dp / grid pitch " + Math.round(column / dp) + "x" + Math.round(row / dp) + "dp");
        if (Math.abs(railColumn - column) > dp || Math.abs(railRow - row) > 2 * dp) {
            throw new AssertionError("Common symbols and grid differ in size: " + passed);
        }
        if (mode.equals("portrait") || mode.equals("landscape")) {
            Bitmap screen = ui.takeScreenshot();
            try { saveScreenshot(screen, "symbols"); } finally { if (screen != null) screen.recycle(); }
        }
        tap("1");
        tap("2");
        expect("symbol digits stay", prefix + "12");
        tap("#button_backspace");
        expect("picker backspace", prefix += "1");
        tap("@");
        key("分词");
        expect("symbol returns", prefix += "@");
        tap("符");
        tap("锁定");
        key("已锁定");
        if (mode.equals("portrait")) {
            ui.waitForIdle(250, 5000);
            Bitmap screen = ui.takeScreenshot();
            try { saveScreenshot(screen, "locked"); } finally { if (screen != null) screen.recycle(); }
        }
        if (mode.equals("portrait") || mode.equals("landscape")) {
            Rect from = key("0"), to = key("1");
            long down = SystemClock.uptimeMillis();
            event(down, MotionEvent.ACTION_DOWN, from.centerX(), from.centerY());
            for (int i = 1; i <= 8; i++) {
                SystemClock.sleep(16);
                event(down, MotionEvent.ACTION_MOVE, from.centerX() + (to.centerX() - from.centerX()) * i / 8, from.centerY());
            }
            event(down, MotionEvent.ACTION_UP, to.centerX(), to.centerY());
            key("|");
            ui.waitForIdle(300, 5000);
            if (!key(rail[0]).equals(fixed[0])) throw new AssertionError("Rail moved on paging");
            tap("|");
            expect("locked second page", prefix += "|");
            tap("1?#");
            key("!");
        }
        tap("!");
        tap(rail[0]);
        tap(",");
        expect("locked grid, rail and bottom", prefix += "!，,");
        tap("( )");
        key("（");
        for (int i = 0; i < rail.length; i++) {
            if (!key(rail[i]).equals(fixed[i])) throw new AssertionError("Rail moved: " + rail[i]);
        }
        tap("（");
        tap("）");
        expect("lock survives category change", prefix += "（）");
        tap("已锁定");
        key("锁定");
        tap("（");
        key("分词");
        expect("unlocked bracket returns", prefix += "（");
        tap("符");
        tap("锁定");
        key("已锁定");
        letters();
        for (int i = 0; i < rail.length; i++) {
            tap("符");
            key("锁定");
            tap(rail[i]);
            key("分词");
            prefix += "，。？\\/~".charAt(i);
            expect(rail[i], prefix);
        }
        tap("符");
        tap("最近使用");
        // The left rail contains the same glyph; the recent-use check must hit the grid.
        ui.waitForIdle(250, 5000);
        Rect recent = keyboard().findAccessibilityNodeInfosByText("？").stream()
                .filter(AccessibilityNodeInfo::isVisibleToUser).map(this::bounds)
                .filter(box -> box.centerX() > fixed[5].right).findFirst()
                .orElseThrow(() -> new AssertionError("Recent symbol missing from grid"));
        tap(recent);
        key("分词");
        expect("recent symbol returns", prefix += "？");
        tap("符");
        tap("1?#");
        tap(".");
        key("分词");
        expect("bottom punctuation", prefix += ".");
        tap("123");
        tap("!?#");
        tap(rail[0]);
        key("!?#");
        tap("6");
        expect("number layout restored", prefix += "，6");
        letters();
        return prefix;
    }

    private void putClip(String value, boolean sensitive) {
        runOnMainSync(() -> {
            ClipData clip = ClipData.newPlainText("CI", value);
            PersistableBundle extras = new PersistableBundle();
            extras.putBoolean("android.content.extra.IS_SENSITIVE", sensitive);
            clip.getDescription().setExtras(extras);
            editor.getSystemService(ClipboardManager.class).setPrimaryClip(clip);
        });
    }

    private void tapTool(String... labels) throws TimeoutException {
        AccessibilityNodeInfo root = keyboard();
        // A fresh clipboard suggestion temporarily replaces the entire toolbar.
        AccessibilityNodeInfo expand = root == null ? null : visible(root, "Expand toolbar", "展开工具栏");
        if (expand != null) {
            tap(bounds(expand));
            ui.waitForIdle(250, 5000);
            root = keyboard();
        }
        AccessibilityNodeInfo button = root == null ? null : visible(root, labels);
        if (button == null) throw new AssertionError("Missing toolbar button: " + labels[0]);
        tap(bounds(button));
    }

    private void toolbar(String english, String chinese) throws TimeoutException {
        ui.waitForIdle(500, 5000);
        tapTool(english, chinese);
        AccessibilityNodeInfo root;
        long deadline = SystemClock.uptimeMillis() + 5000;
        do {
            root = keyboard();
            if (root != null && visible(root, "Back to keyboard", "返回键盘") != null) return;
            SystemClock.sleep(80);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError("Toolbar did not open: " + english);
    }

    private void checkEditing() throws TimeoutException {
        key("分词");
        for (String behavior : new String[]{"copy", "native", "copy-only", "moved", "reject"}) {
            int previous = editor.handled;
            runOnMainSync(() -> {
                editor.cutBehavior = behavior;
                editor.field.getText().replace(0, editor.field.length(), "前内容内容后");
                editor.field.setSelection(1, 3);
            });
            ui.waitForIdle(250, 5000);
            boolean copy = behavior.equals("copy");
            if (copy) toolbar("Text Editing", "文本编辑");
            tap(editor.getString(copy ? android.R.string.copy : android.R.string.cut));
            long deadline = SystemClock.uptimeMillis() + 5000;
            while (editor.handled == previous && SystemClock.uptimeMillis() < deadline) SystemClock.sleep(50);
            if (editor.handled != previous + 1) throw new AssertionError("Missing or repeated " + behavior);
            ui.waitForIdle(350, 5000);
            boolean remove = behavior.equals("native") || behavior.equals("copy-only");
            String expected = remove ? "前内容后" : "前内容内容后";
            runOnMainSync(() -> {
                actual = editor.field.getText().toString();
                selectionStart = editor.field.getSelectionStart();
                ClipboardManager manager = editor.getSystemService(ClipboardManager.class);
                ClipData clip = manager.getPrimaryClip();
                if (clip == null || !"内容".contentEquals(clip.getItemAt(0).getText())) actual += " [bad clipboard]";
            });
            if (!actual.equals(expected) || (remove && selectionStart != 1)) {
                throw new AssertionError(behavior + ": " + actual + " @" + selectionStart);
            }
            passed.add(behavior);
        }
    }

    private void clipboard() throws TimeoutException {
        // Only used in a fresh disposable user. Never read or save the host clipboard.
        String first = "FlowFixture-A42";
        String second = "FlowFixture-B73";
        key("分词");
        if (mode.equals("clips-locked")) {
            tap("N");
            tap("I");
            tap("你");
            expect("typing survives key loss", "你");
            toolbar("Clipboard", "剪贴板");
            key("剪贴板历史已锁定，无法读取或保存。");
            putClip("FlowFixture-must-not-save", false);
            ui.waitForIdle(500, 5000);
            if (visible(keyboard(), first, second, "FlowFixture-must-not-save") != null) {
                throw new AssertionError("Clipboard open with unavailable key");
            }
            passed.add("unavailable key blocks clipboard");
            return;
        }
        toolbar("Clipboard", "剪贴板");
        expect("clipboard opens without inserting text", "");
        if (mode.equals("clips-write")) {
            putClip(first, false);
            key(first);
            putClip(second, false);
            key(second);
            putClip(first, true);
            key("•".repeat(first.length()));
            putClip(first, false);
            ui.waitForIdle(350, 5000);
            if (keyboard().findAccessibilityNodeInfosByText(first).stream()
                    .filter(AccessibilityNodeInfo::isVisibleToUser).count() != 1) {
                throw new AssertionError("Duplicate unmasked clip");
            }
        }
        key("•".repeat(first.length()));
        tap(second);
        expect("paste saved history", second);
        tap(first);
        expect("paste after deduplication", second + first);
        if (new java.io.File(editor.getDataDir().getParentFile(), FLOW + "/databases/clbdb").canRead()) {
            throw new AssertionError("Independent editor can read keyboard database");
        }
        passed.add("sensitive copy masked and ordinary editor cannot open clbdb");
    }


    private void exercise() throws IOException, TimeoutException {
        if (mode.equals("portrait")) {
            long deadline = SystemClock.uptimeMillis() + 120000;
            while (SystemClock.uptimeMillis() < deadline) {
                AccessibilityNodeInfo root = keyboard();
                if (root != null) {
                    boolean loading = visible(root, "正在准备中文词库…") != null;
                    if (visible(root, "分词") != null) {
                        if (loading) throw new AssertionError("Keys exposed during dictionary preparation");
                        break;
                    }
                    if (loading && passed.isEmpty()) passed.add("preparing dictionary");
                }
                SystemClock.sleep(100);
            }
        }
        key("分词");
        key("#button_space");
        key("#button_return");
        key("#button_backspace");
        key("中");
        key("123");
        key("符");
        // Wait for the newly bound IME's initial window, subtype and layout changes.
        ui.waitForIdle(500, 10000);
        snapshot("keyboard");
        if (mode.equals("portrait") || mode.equals("border-off") || mode.equals("disabled")) {
            tapTool("Voice input", "语音输入");
            ui.waitForIdle(250, 5000);
            awaitEditorFocus();
            expect("disabled microphone leaves editor untouched", "");
            Rect space = key("#button_space");
            long down = SystemClock.uptimeMillis();
            event(down, MotionEvent.ACTION_DOWN, space.centerX(), space.centerY());
            SystemClock.sleep(android.view.ViewConfiguration.getLongPressTimeout() + 100L);
            event(down, MotionEvent.ACTION_UP, space.centerX(), space.centerY());
            ui.waitForIdle(250, 5000);
            awaitEditorFocus();
            expect("disabled hold stays in editor", "");
        }
        String mixed = "帮我 check 一下";
        for (char c : "BANGWOCHECKYIXIA".toCharArray()) tap(String.valueOf(c));
        key(mixed);
        tap("#button_space");
        expect("mixed commit", mixed);
        tap("中");
        key("英");
        tap("a");
        expect("Latin", mixed + "a");
        tap("#button_backspace");
        expect("delete", mixed);
        tap("英");
        key("分词");
        Rect q = key("Q");
        int distance = Math.max(key("A").centerY() - q.centerY(),
                Math.round(48 * editor.getResources().getDisplayMetrics().density));
        long start = SystemClock.uptimeMillis();
        event(start, MotionEvent.ACTION_DOWN, q.centerX(), q.centerY());
        event(start, MotionEvent.ACTION_MOVE, q.centerX(), q.centerY() - distance);
        event(start, MotionEvent.ACTION_UP, q.centerX(), q.centerY() - distance);
        expect("swipe Q", mixed + "1");
        tap("123");
        key("ABC");
        tap("5");
        expect("number pad", mixed + "15");
        letters();
        String prefix = symbols(mixed + "15");
        String face = new String(Character.toChars(0x1f600));
        String neighbor = new String(Character.toChars(0x1f603));
        openFaces(neighbor);
        if (visible(keyboard(), "常用逗号", "锁定", "已锁定") != null) throw new AssertionError("Symbol controls in emoji picker");
        selectFace(face, neighbor, false);
        expect("face", prefix + face);
        tap(":-)");
        tap(":D");
        prefix += face + ":D";
        expect("emoticon", prefix);
        letters();
        openFaces(neighbor);
        selectFace(face, neighbor, true);
        expect("recent", prefix + face);
        letters();
        tap("#button_backspace");
        expect("back to typing", prefix);
        tap("N");
        tap("I");
        tap("你");
        expect("candidate tap", prefix + "你");
        tap("中");
        key("英");
        String alphabet = "abcdefghijklmnopqrstuvwxyz";
        for (char c : alphabet.toCharArray()) tap(String.valueOf(c));
        prefix += "你" + alphabet;
        expect("26 keys", prefix);
        tap("英");
        key("分词");
        noEmoji("XIAOKU", "笑哭", 0x1f602, prefix);
        noEmoji("DIANZAN", "点赞", 0x1f44d, prefix + "笑哭");
    }
}
