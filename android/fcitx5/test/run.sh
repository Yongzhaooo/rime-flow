#!/usr/bin/env bash
# Disposable Android 15 Google APIs AVD. Never install on a default or attached device.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
apk=$(realpath "${1:?expected a signed Rime Flow APK}")
sdk=${ANDROID_HOME:?set ANDROID_HOME}
bt=$sdk/build-tools/36.1.0
platform=$sdk/platforms/android-36/android.jar
export PATH="$sdk/platform-tools:$sdk/cmdline-tools/latest/bin:$sdk/emulator:$PATH"
mkdir -p .work/android-check
out=$(mktemp -d "$PWD/.work/android-check/run.XXXXXXXX")
echo "Android check: $out"
sha256sum "$apk" | tee "$out/apk.sha256"
"$bt/apksigner" verify --print-certs "$apk" > "$out/signature.txt"
if [[ ${REQUIRE_OFFICIAL_SIGNER:-0} == 1 ]]; then
    # The update identity of the published app. A valid debug signature is not a release.
    grep -Fxq 'Signer #1 certificate SHA-256 digest: e8bd5f2dc39d5fb5dabbae4ef48eb8f16d4e71a9357cdfe06b3cb0db30fc254f' "$out/signature.txt" ||
        { echo 'Wrong release signing certificate' >&2; exit 1; }
fi
abi=${2:?expected arm64-v8a or x86_64}
python3 -B "$here/../check_apk.py" "$apk" --abi "$abi"
# Android's x86 native bridge crashes in the arm64 ONNX runtime at library load.
if [[ $abi == arm64-v8a ]]; then
    echo 'ARM package verified; UI runs separately on the native x86_64 build.'
    exit 0
fi

# Build the isolated consumer using only SDK tools. The APK under test stays unchanged.
work=$(mktemp -d "$out/temp.XXXXXXXX")
audio=-no-audio
export ANDROID_AVD_HOME=$work/avd
name=flow-${work##*.}
port=${FLOW_EMULATOR_PORT:-5582}
serial=emulator-$port
emu_pid=
cue_pid=
cleanup() {
    if [[ -n $cue_pid ]]; then kill "$cue_pid" 2>/dev/null || true; fi
    if [[ -n $emu_pid ]]; then
        kill "$emu_pid" 2>/dev/null || true
        wait "$emu_pid" || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
mkdir -p "$ANDROID_AVD_HOME" "$work/classes"
javac -encoding UTF-8 --release 11 -classpath "$platform" -d "$work/classes" "$here"/*.java
"$bt/d8" --lib "$platform" --min-api 30 --output "$work" "$work"/classes/net/rimeflow/check/*.class
if [[ -n ${FLOW_TEST_MODEL:-} ]]; then
    "$bt/d8" --lib "$platform" --min-api 30 --output "$work/voice.jar" \
        "$work/classes/org/fcitx/fcitx5/android/input/voice/NativeVoice.class"
    uv run -q --no-project --with espeakng-loader==0.2.4 python -B "$here/speech.py" "$work"
    # The emulated microphone plays this file, started over on request. No audio device is opened.
    ffmpeg -v error -f s16le -ac 1 -ar 16000 -i "$work/sample.pcm" -af adelay=4000,apad=pad_dur=60 \
        -ar 44100 -ac 2 "$work/mic.wav"
    export QEMU_AUDIO_DRV=wav QEMU_WAV_IN_PATH=$work/mic.wav QEMU_WAV_PATH=/dev/null
    audio=-allow-host-audio
fi
"$bt/aapt2" link -I "$platform" --manifest "$here/AndroidManifest.xml" -o "$work/editor.apk"
jar uf "$work/editor.apk" -C "$work" classes.dex
keytool -genkeypair -keystore "$work/editor.jks" -storepass android -keypass android -alias editor \
    -keyalg RSA -validity 1 -dname CN=Editor >/dev/null
"$bt/apksigner" sign --ks "$work/editor.jks" --ks-pass pass:android "$work/editor.apk"

if adb devices | grep -q "^${serial}[[:space:]]"; then
    echo "$serial is already in use" >&2; exit 1
fi
avdmanager create avd -n "$name" -k 'system-images;android-35;google_apis;x86_64' -d pixel_6 <<<no > "$out/avd.log"
# Two guest cores leave a small host more time for the virtual sound card, which stalls when it runs late.
emulator -avd "$name" -port "$port" -cores 2 -no-window "$audio" -no-snapshot -no-boot-anim \
    -gpu swiftshader_indirect -no-metrics > "$out/emulator.log" 2>&1 &
emu_pid=$!
device() { adb -s "$serial" "$@"; }
timeout 180 adb -s "$serial" wait-for-device
[[ $(device emu avd name | head -1 | tr -d '\r') == "$name" ]] || { echo 'Unexpected emulator' >&2; exit 1; }
timeout 180 adb -s "$serial" shell 'until getprop sys.boot_completed | grep -q ^1; do sleep 1; done'
device shell input keyevent KEYCODE_WAKEUP
device shell wm dismiss-keyguard
device shell cmd connectivity airplane-mode enable
device shell svc wifi disable
device shell svc data disable
# Wait for the framework to actually detach its default network before installing the IME.
timeout 30 adb -s "$serial" shell 'until dumpsys connectivity | grep "Active default network: none" >/dev/null; do sleep 1; done'
# The positive control below uses an attached Wi-Fi network but refuses HTTP(S) locally.
# No model or credentials are needed. Never apply this to an attached USB device.
device shell settings put global http_proxy 127.0.0.1:9
device logcat -c
device shell settings put secure show_ime_with_hard_keyboard 1
device shell settings put global animator_duration_scale 0
device shell settings put global transition_animation_scale 0
device shell settings put global window_animation_scale 0
ime=io.github.yongzhaooo.rimeflow/org.fcitx.fcitx5.android.input.FcitxInputMethodService
install_ime() {
    device install --no-incremental "$@"
    # Package installation can finish before InputMethodManager handles the package broadcast.
    timeout 30 adb -s "$serial" shell "until ime list -a -s | grep -Fx '$ime' >/dev/null; do sleep 0.2; done"
}
install_ime "$apk"
device install --no-incremental "$work/editor.apk"
original=$(device shell settings get secure default_input_method)
device shell ime enable "$ime"
device shell ime set "$ime"
[[ $(device shell settings get secure default_input_method) == "$ime" ]]
main=io.github.yongzhaooo.rimeflow/org.fcitx.fcitx5.android.ui.main.MainActivity
# Android answers a force stop by selecting the system keyboard, but only some time later.
# Wait for that, or it can undo the `ime set` that follows.
stop_app() {
    device shell am force-stop io.github.yongzhaooo.rimeflow
    timeout 30 adb -s "$serial" shell "while settings get secure default_input_method | grep -Fx '$ime' >/dev/null; do sleep 0.2; done"
}
# Switch to the system keyboard before replacing ours. Changing the setting alone does not
# detach the service until an editor takes focus, and on a hosted emulator one launch may
# never get that far, so start the editor again and keep what the device showed.
detach_ime() {
    local try
    device shell ime set "$original"
    for try in 1 2 3; do
        device shell am start -W -n "net.rimeflow.check/.KeyboardCheck\\\$Editor"
        if timeout 20 adb -s "$serial" shell "until dumpsys input_method | grep -F 'mCurId=$original ' >/dev/null; do sleep 1; done"; then
            return 0
        fi
        echo "System keyboard not attached, attempt $try" >&2
        timeout 20 adb -s "$serial" shell dumpsys input_method > "$out/detach-$try-ime.log" || true
        timeout 20 adb -s "$serial" shell dumpsys window windows > "$out/detach-$try-window.log" || true
        timeout 20 adb -s "$serial" exec-out screencap -p > "$out/detach-$try-failure.png" || true
        device shell am force-stop net.rimeflow.check
    done
    return 1
}

exercise() {
    local mode=$1 label=${2:-$1}
    device shell wm size | tee "$out/$label-size.txt"
    local screenshot=/sdcard/Android/data/net.rimeflow.check/files/keyboard.png
    device shell rm -f "$screenshot"
    if ! timeout 155 adb -s "$serial" shell am instrument -w -e mode "$mode" -e border "${3:-off}" net.rimeflow.check/.KeyboardCheck | tee "$out/$label.log" ||
            ! grep -Fxq 'INSTRUMENTATION_RESULT: result=FLOW_OK' "$out/$label.log" ||
            ! grep -Fxq 'INSTRUMENTATION_CODE: -1' "$out/$label.log"; then
        if device shell test -s "$screenshot"; then device pull "$screenshot" "$out/$label.png"; fi
        device exec-out screencap -p > "$out/$label-failure.png"
        device logcat -d -b crash > "$out/crash.log"
        device shell dumpsys input_method > "$out/ime.log"
        device logcat -d -s ActivityManager AndroidRuntime InputMethodManagerService Fcitx > "$out/system.log"
        return 1
    fi
    case $mode in
        voice-*|landscape-voice|privacy-*|settings-*|clips-*|edit|photo-import-*|photo-toggle|benchmark) ;;
        *) device pull "$screenshot" "$out/$label.png" ;;
    esac
    case $mode in
        portrait|landscape) device pull /sdcard/Android/data/net.rimeflow.check/files/symbols.png "$out/$mode-symbols.png" ;;
    esac
    if [[ $mode == portrait ]]; then device pull /sdcard/Android/data/net.rimeflow.check/files/locked.png "$out/locked.png"; fi
}
voice_requests() {
    device logcat -d -v raw -s FlowVoiceModel:I | sed -n -e '/^probe$/p' -e '/^fetch$/p' > "$out/$1.requests.log"
}
assert_no_voice() {
    voice_requests "$1"
    [[ ! -s $out/$1.requests.log ]] || { echo "Unexpected voice transfer: $1" >&2; exit 1; }
    if ! device shell test ! -d /sdcard/Android/data/io.github.yongzhaooo.rimeflow/files/voice-model; then
        echo "Voice model storage initialized without consent: $1" >&2; exit 1
    fi
}
# Start the editor before waiting for a deployment marker: a visible keyboard must work.
exercise portrait
assert_no_voice undecided
read -r width height < <(device shell wm size | sed -n 's/^Physical size: \([0-9]*\)x\([0-9]*\)$/\1 \2/p')
device shell cmd uimode night yes
exercise builtin-cap-dark
device shell wm size "$((height * 9 / 10))x$((width * 9 / 10))"
exercise landscape-builtin-cap-dark
device shell cmd uimode night no
exercise landscape-builtin-cap-light
device shell wm size reset
device shell am start -W -n "$main"
exercise border-off
assert_no_voice declined
device shell cmd uimode night yes
exercise builtin-flat-dark
device shell cmd uimode night no
device shell wm size "$((height * 9 / 10))x$((width * 9 / 10))"
exercise landscape
device shell cmd uimode night yes
exercise landscape-dark
device shell cmd uimode night no
device shell wm size reset
detach_ime
install_ime -r "$apk"
# Reopen the app before the editor, just as on first install, so Fcitx can reconnect.
device shell am start -W -n io.github.yongzhaooo.rimeflow/org.fcitx.fcitx5.android.ui.main.MainActivity
device shell input keyevent KEYCODE_HOME
device shell ime set "$ime"
[[ $(device shell settings get secure default_input_method) == "$ime" ]]
exercise reinstalled
assert_no_voice reinstalled
# Keep cellular disabled so the default network cannot race Wi-Fi and select the metered path.
device shell settings put global heads_up_notifications_enabled 0
device shell svc wifi enable
timeout 45 adb -s "$serial" shell 'until dumpsys connectivity | grep -E "Active default network: [0-9]+" >/dev/null; do sleep 1; done'
device shell am start -W -n io.github.yongzhaooo.rimeflow/org.fcitx.fcitx5.android.ui.main.MainActivity
assert_no_voice connected
# Verify actual key layout and candidate selection, not just values in the slider dialog.
for size in small large; do
    exercise "settings-$size"
    if [[ $size == small ]]; then portrait=10; else portrait=90; fi
    exercise "height-$portrait"
    device shell wm size "$((height * 9 / 10))x$((width * 9 / 10))"
    exercise "landscape-height-$((100 - portrait))"
    device shell wm size reset
    device shell am start -W -n "$main"
done
for prefix in '' landscape-; do
    low=$(sed -n 's/^INSTRUMENTATION_RESULT: height=//p' "$out/${prefix}height-10.log")
    high=$(sed -n 's/^INSTRUMENTATION_RESULT: height=//p' "$out/${prefix}height-90.log")
    [[ -n $low && -n $high && $low -lt $high ]] || { echo "Height did not change: $low -> $high" >&2; exit 1; }
done
exercise settings-default
exercise voice-on
device shell test -d /sdcard/Android/data/io.github.yongzhaooo.rimeflow/files/voice-model
if ! timeout 10 adb -s "$serial" logcat -v raw -s FlowVoiceModel:I -m 1 -e '^probe$' > "$out/probe.log"; then
    device exec-out screencap -p > "$out/voice-on-failure.png"
    echo 'Missing positive voice probe' >&2; exit 1
fi
voice_requests enabled
grep -Fxq probe "$out/enabled.requests.log"
exercise voice-off
voice_requests stopped
device shell input keyevent KEYCODE_HOME
exercise disabled
voice_requests disabled
cmp "$out/stopped.requests.log" "$out/disabled.requests.log"
exercise privacy-write
device shell am force-stop net.rimeflow.check
exercise privacy-read

if [[ -n ${FLOW_TEST_MODEL:-} ]]; then
    device shell mkdir /data/local/tmp/test-model
    for part in encoder.int8.onnx decoder.onnx joiner.int8.onnx tokens.txt bpe.model; do
        device push "$FLOW_TEST_MODEL/$part" /data/local/tmp/test-model/ >/dev/null
    done
    device push "$work/voice.jar" "$work/sample.pcm" "$work/tail.pcm" /data/local/tmp/ >/dev/null
    device shell chmod 444 /data/local/tmp/voice.jar
    package=$(device shell pm path io.github.yongzhaooo.rimeflow)
    lib=${package#package:}
    if ! device shell "CLASSPATH=/data/local/tmp/voice.jar app_process /system/bin org.fcitx.fcitx5.android.input.voice.NativeVoice ${lib%/*}/lib/x86_64 /data/local/tmp/test-model /sdcard/Android/data/io.github.yongzhaooo.rimeflow/files/data/rime /data/local/tmp/sample.pcm /data/local/tmp/tail.pcm" | tee "$out/voice-jni.log"; then
        device logcat -d -b crash | tee "$out/crash.log"
        exit 1
    fi
    [[ $(grep -c '^JNI -0ms: ' "$out/voice-jni.log") == 2 && $(grep -c '^JNI -300ms: ' "$out/voice-jni.log") == 2 ]]
fi

# Only elevate adbd on this disposable AVD, after running all native consumers as shell.
# Inspect the actual IME database, not the editor's separate storage experiment.
device root
timeout 30 adb -s "$serial" wait-for-device
[[ $(device shell id -u) == 0 && $(device emu avd name | head -1 | tr -d '\r') == "$name" ]]

if [[ -n ${FLOW_TEST_MODEL:-} ]]; then
    # Speak and let go through the real microphone path, with the model where the
    # app looks for it. Files pushed by the shell belong to it, so hand them over.
    model=/data/media/0/Android/data/io.github.yongzhaooo.rimeflow/files/voice-model
    stop_app
    device shell "rm -rf $model && cp -r /data/local/tmp/test-model $model &&
        chown -R \$(stat -c %u /data/data/io.github.yongzhaooo.rimeflow):ext_data_rw $model && chmod 2770 $model"
    device shell pm grant io.github.yongzhaooo.rimeflow android.permission.RECORD_AUDIO
    device shell am start -W -n "$main"
    exercise voice-on voice-ready
    device shell input keyevent KEYCODE_HOME
    device shell ime set "$ime"
    adb -s "$serial" logcat -v raw -T 1 -s FlowMic:I </dev/null |
        while read -r line; do if [[ $line == speak ]]; then device emu avd rewindaudio </dev/null; fi; done > "$out/cues.log" &
    cue_pid=$!
    exercise voice-speak
    device shell wm size "$((height * 9 / 10))x$((width * 9 / 10))"
    exercise landscape-voice
    device shell wm size reset
    device shell cat /data/user/0/io.github.yongzhaooo.rimeflow/no_backup/voice.log > "$out/voice.log"
    device shell am start -W -n "$main"
    exercise voice-off voice-done
    device shell input keyevent KEYCODE_HOME
fi
check_history() {
    local phase=$1
    local dir=$work/$phase
    mkdir "$dir"
    device pull /data/user/0/io.github.yongzhaooo.rimeflow/databases "$dir" >/dev/null
    python3 -B "$here/check_history.py" "$dir/databases" "$phase"
}
exercise clips-write
check_history fresh
# Exercise screen-off and process recreation on the disposable device only.
device shell input keyevent KEYCODE_SLEEP
timeout 15 adb -s "$serial" shell 'until dumpsys power | grep "mWakefulness=Asleep" >/dev/null; do sleep 0.2; done'
device shell input keyevent KEYCODE_WAKEUP
device shell wm dismiss-keyguard
stop_app
device shell am start -W -n "$main"
device shell input keyevent KEYCODE_HOME
device shell ime set "$ime"
exercise clips-read fresh-unlocked
exercise edit
for kind in checker light dark; do
    exercise "photo-import-$kind"
    for border in off on; do
        exercise "photo-check-$kind" "$kind-$border" "$border"
        device shell wm size "$((height * 9 / 10))x$((width * 9 / 10))"
        exercise "landscape-photo-check-$kind" "$kind-$border-landscape" "$border"
        device shell wm size reset
        exercise photo-toggle "$kind-toggle-$border"
        expected=true
        if [[ $border == on ]]; then expected=false; fi
        grep -Fxq "INSTRUMENTATION_RESULT: border=$expected" "$out/$kind-toggle-$border.log"
    done
done

# Required in Actions, optional locally. Both inputs must already have the same signer;
# never re-sign a user-supplied APK or touch a host device to make an update succeed.
if [[ -n ${FLOW_UPGRADE_FROM:-} ]]; then
    "$bt/apksigner" verify --print-certs "$FLOW_UPGRADE_FROM" > "$out/previous-signature.txt"
    previous_cert=$(grep 'certificate SHA-256 digest:' "$out/previous-signature.txt")
    current_cert=$(grep 'certificate SHA-256 digest:' "$out/signature.txt")
    [[ $previous_cert == "$current_cert" ]] || { echo 'Different upgrade signers' >&2; exit 1; }
    version() { "$bt/aapt2" dump badging "$1" | sed -n "s/^package: name='io.github.yongzhaooo.rimeflow' versionCode='\\([0-9]*\\)'.*/\\1/p"; }
    old=$(version "$FLOW_UPGRADE_FROM")
    new=$(version "$apk")
    [[ -n $old && -n $new && $old -lt $new ]] || { echo 'Expected older version of Rime Flow' >&2; exit 1; }
    echo "Upgrade: $old -> $new"
    sha256sum "$FLOW_UPGRADE_FROM" >> "$out/apk.sha256"
    device shell svc wifi disable
    device shell ime set "$original"
    device uninstall io.github.yongzhaooo.rimeflow
    install_ime "$FLOW_UPGRADE_FROM"
    device shell ime enable "$ime"
    device shell ime set "$ime"
    device shell am start -W -n "$main"
    timeout 120 adb -s "$serial" shell 'until grep -q last_build_time /sdcard/Android/data/io.github.yongzhaooo.rimeflow/files/data/rime/user.yaml 2>/dev/null; do sleep 1; done'
    exercise legacy
    exercise benchmark benchmark-before
    exercise benchmark benchmark-before-repeat
    exercise clips-write legacy-clips-write
    check_history legacy
    detach_ime
    install_ime -r "$apk"
    device shell ime set "$ime"
    device shell am start -W -n "$main"
    exercise upgraded
    exercise benchmark benchmark-after
    exercise benchmark benchmark-after-repeat
    exercise clips-read
    check_history migrated
    # Lose the wrapped keys in a disposable copy, not the device keystore. The next
    # launch must refuse to overwrite surviving history and continue to accept typing.
    stop_app
    device shell 'sqlite3 /data/user/0/io.github.yongzhaooo.rimeflow/databases/clbdb "UPDATE envelope SET keys=zeroblob(80)"'
    device shell am start -W -n "$main"
    device shell input keyevent KEYCODE_HOME
    device shell ime set "$ime"
    exercise clips-locked
    check_history locked
fi
sha256sum -c "$out/apk.sha256"
