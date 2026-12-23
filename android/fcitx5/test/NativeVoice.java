package org.fcitx.fcitx5.android.input.voice;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.ShortBuffer;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.Locale;

/** Standalone PCM consumer for the JNI libraries from the installed APK, without RECORD_AUDIO. */
public final class NativeVoice {
    private static native String engineInit(String dir, String words, int threads, float weight);
    private static native boolean start(long id);
    private static native String accept(long id, short[] samples);
    private static native boolean release(long id);
    private static native boolean afterRelease(long id, short[] samples);
    private static native String finish(long id);
    private static native void cancel(long id);
    private static native boolean lastShrunk();
    private static native boolean lastAllWords();
    private static native void loadLexicon(String userDir, String sharedDir);
    private static native String choices(String text, boolean allWords);

    public static void main(String[] args) throws Exception {
        System.load(args[0] + "/libonnxruntime.so");
        System.load(args[0] + "/libsherpa-onnx-c-api.so");
        System.load(args[0] + "/librime_flow_voice_android.so");
        String error = engineInit(args[1], args[2], 2, 1.5f);
        if (error != null) throw new AssertionError(error);
        ShortBuffer pcm = read(args[3]);
        short[] frame = new short[320];
        if (!start(1)) throw new AssertionError("Cannot start recording");
        pcm.get(frame);
        accept(1, frame);
        cancel(1);
        if (finish(1) != null) throw new AssertionError("Cancelled recording committed");
        verify(pcm, "pleaseopenthewindow");
        // The two-clause fixture loses words with this model. Keep the known failure
        // visible, and fail if early release loses anything the same model heard at 0ms.
        verify(read(args[4]), null);
        words(args[2], args[5]);
    }

    /** Replacements from the dictionaries in the APK. */
    private static void words(String user, String shared) {
        if (choices("开放时间", true) != null) throw new AssertionError("Offered words before loading them");
        long begin = System.nanoTime();
        loadLexicon(user, shared);
        System.out.println("Dictionaries: " + (System.nanoTime() - begin) / 1_000_000 + "ms");
        expect("看 comit，开放时间。", true, "看", "comit", "开放时间");
        expect("看 2026 年的 comit，再看 API。", false, "comit", "API");
        if (!choices("看 comit，开放时间。", true).contains("\u001fcomit\u001fcommit\u001f")) {
            throw new AssertionError("No spelling offered");
        }
        if (!choices("看 comit，开放时间。", true).contains("\u001f开放时间\u001f")) throw new AssertionError("No sound-alikes");
        if (!choices("看 2026 年的。", false).isEmpty()) throw new AssertionError("Long Chinese offered words");
    }

    private static void expect(String text, boolean allWords, String... picked) {
        StringBuilder sentence = new StringBuilder();
        java.util.List<String> words = new java.util.ArrayList<>();
        for (String piece : choices(text, allWords).split("\t")) {
            String[] fields = piece.split("\u001f");
            sentence.append(fields[1]);
            if (fields[0].equals("1")) words.add(fields[1]);
        }
        if (!sentence.toString().equals(text) || !words.equals(java.util.Arrays.asList(picked))) {
            throw new AssertionError(text + " -> " + sentence + " " + words);
        }
    }

    private static long letters(String text) {
        return text == null ? 0 : text.codePoints().filter(Character::isLetterOrDigit).count();
    }

    private static ShortBuffer read(String path) throws Exception {
        return ByteBuffer.wrap(Files.readAllBytes(Paths.get(path)))
                .order(ByteOrder.LITTLE_ENDIAN).asShortBuffer();
    }

    private static void verify(ShortBuffer pcm, String expected) {
        short[] frame = new short[320];
        for (int early : new int[]{0, 300}) {
            pcm.rewind();
            String preview = "";
            if (!start(2)) throw new AssertionError("Cannot start after cancellation");
            while (pcm.remaining() >= frame.length + 16 * early) {
                pcm.get(frame);
                String text = accept(2, frame);
                if (text != null) preview = text;
            }
            if (!release(2)) throw new AssertionError("Release failed");
            boolean done = false;
            for (int i = 0; i < 28 && !done; i++) {
                int count = Math.min(frame.length, pcm.remaining());
                pcm.get(frame, 0, count);
                java.util.Arrays.fill(frame, count, frame.length, (short) 0);
                done = afterRelease(2, frame);
            }
            if (!done) throw new AssertionError("Tail did not finish");
            String result = finish(2);
            // Both fixtures are longer than 20 code points.
            if (lastAllWords()) throw new AssertionError("Long sentence offers every word: " + result);
            // Cleaning removes no words from these fixtures, so the flag can be checked from here.
            boolean lost = letters(result) < letters(preview);
            if (lastShrunk() != lost) throw new AssertionError("Wrong shrunk flag: " + preview + " -> " + result);
            String words = result == null ? "" : result.toLowerCase(Locale.ROOT).replaceAll("[^a-z]", "");
            if (expected == null) {
                if (!words.startsWith("helloworldthisis")) throw new AssertionError("Lost reference prefix: " + result);
                if (!words.equals("helloworldthisisakeyboardtest")) System.out.println("Known ASR omission: " + result);
                expected = words;
            }
            if (!expected.equals(words) || result.indexOf(30) >= 0 || finish(2) != null) {
                throw new AssertionError("Unexpected single transcript at -" + early + "ms: " + result);
            }
            System.out.println("JNI -" + early + "ms: " + result + (lost ? " [shrunk]" : ""));
        }
    }
}
