package com.flint.installer;

import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Deque;
import java.util.List;
import java.util.zip.CRC32;

import javax.crypto.Cipher;
import javax.crypto.spec.IvParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/** The watch's wire protocol (a port of cmf-watch-utils' cmf_watch.py + ota_client.py):
 *  frames F5 | len BE u16 | cmd1 | count | index | cmd2 | body, body = payload+CRC32LE,
 *  AES-128-CBC (fixed IV) once a key is set. Pairing: AT GETSECRET on the shell channel,
 *  then 0x8047/0x8048 challenge-response; reconnect: 0x8049/0x804B nonce -> session key
 *  sha256(nonce + authkey)[:16]. OTA: 0x9052 INIT1, 0x9040 INIT2, then the watch pulls
 *  224-byte chunks with 0xA042 range requests. */
final class WatchClient {
    interface Listener {
        void onLog(String s);
        void onProgress(int doneBytes, int totalBytes, String stage);
        void onDone(String message);
        void onError(String message);
    }

    static final byte[] IV = hex("5051525354555657606162636465665A");
    static final String CMD_W = "0000fff2-0000-1000-8000-00805f9b34fb";
    static final String CMD_N = "0000fff1-0000-1000-8000-00805f9b34fb";
    static final String SH_W = "77d4ff01-2fe2-2334-0d35-9ccd078f529c";
    static final String SH_N = "77d4ff02-2fe2-2334-0d35-9ccd078f529c";
    static final String OTA_W = "02f00000-0000-0000-0000-00000000ff01";
    static final String OTA_N = "02f00000-0000-0000-0000-00000000ff02";

    private final Listener listener;
    private final List<byte[]> cmdQueue = new ArrayList<>();
    private final ByteArrayOutputStream shellBuf = new ByteArrayOutputStream();
    private final Deque<Frame> frames = new ArrayDeque<>();
    private byte[] rxBuf = new byte[0];
    private byte[] key; // null = plaintext (pair request), authkey, then session key
    private byte[] authkey;
    private final SecureRandom rnd = new SecureRandom();
    private volatile boolean cancelled;

    WatchClient(Listener listener) {
        this.listener = listener;
    }

    void cancel() {
        cancelled = true;
    }

    // ---- transport hooks filled by the activity's BluetoothGattCallback ----
    BleTransport transport;

    interface BleTransport {
        void write(String uuid, byte[] data, boolean withResponse);
    }

    synchronized void onNotify(String uuid, byte[] data) {
        if (uuid.equalsIgnoreCase(SH_N)) {
            shellBuf.write(data, 0, data.length);
            return;
        }
        if (!uuid.equalsIgnoreCase(CMD_N) && !uuid.equalsIgnoreCase(OTA_N)) {
            return;
        }
        rxBuf = concat(rxBuf, data);
        parseFrames();
    }

    private void parseFrames() {
        while (rxBuf.length >= 11 && (rxBuf[0] & 0xFF) == 0xF5) {
            int len = u16be(rxBuf, 1);
            int total = 11 + len;
            if (rxBuf.length < total) {
                return;
            }
            Frame f = new Frame();
            f.cmd1 = u16be(rxBuf, 3);
            f.count = u16be(rxBuf, 5);
            f.index = u16be(rxBuf, 7);
            f.cmd2 = u16be(rxBuf, 9);
            f.body = Arrays.copyOfRange(rxBuf, 11, total);
            f.encrypted = len > 0 && len % 16 == 0;
            rxBuf = Arrays.copyOfRange(rxBuf, total, rxBuf.length);
            synchronized (frames) {
                frames.add(f);
            }
        }
        if (rxBuf.length > 0 && (rxBuf[0] & 0xFF) != 0xF5) {
            rxBuf = new byte[0]; // resync: drop garbage (the parser in cmf-watch-utils does the same)
        }
    }

    private Frame waitCmd(int wantCmd2, long timeoutMs) {
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < deadline && !cancelled) {
            synchronized (frames) {
                Frame f = frames.poll();
                if (f != null) {
                    if (f.cmd2 == wantCmd2) {
                        return f;
                    }
                    continue;
                }
            }
            sleep(30);
        }
        return null;
    }

    private void sleep(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    // ---- crypto / framing helpers ----
    static byte[] hex(String s) {
        byte[] out = new byte[s.length() / 2];
        for (int i = 0; i < out.length; i++) {
            out[i] = (byte) Integer.parseInt(s.substring(2 * i, 2 * i + 2), 16);
        }
        return out;
    }

    static String hex(byte[] b) {
        StringBuilder sb = new StringBuilder();
        for (byte x : b) {
            sb.append(String.format("%02x", x));
        }
        return sb.toString();
    }

    static byte[] concat(byte[] a, byte[] b) {
        byte[] out = Arrays.copyOf(a, a.length + b.length);
        System.arraycopy(b, 0, out, a.length, b.length);
        return out;
    }

    static int u16be(byte[] b, int off) {
        return ((b[off] & 0xFF) << 8) | (b[off + 1] & 0xFF);
    }

    static void put16be(byte[] b, int off, int v) {
        b[off] = (byte) (v >> 8);
        b[off + 1] = (byte) v;
    }

    static byte[] crc32le(byte[] data) {
        CRC32 crc = new CRC32();
        crc.update(data);
        long v = crc.getValue();
        return new byte[]{(byte) v, (byte) (v >> 8), (byte) (v >> 16), (byte) (v >> 24)};
    }

    static byte[] aesEnc(byte[] key, byte[] data) throws Exception {
        Cipher c = Cipher.getInstance("AES/CBC/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, new SecretKeySpec(key, "AES"), new IvParameterSpec(IV));
        int pad = 16 - (data.length % 16);
        byte[] padded = Arrays.copyOf(data, data.length + pad);
        Arrays.fill(padded, data.length, padded.length, (byte) pad);
        return c.doFinal(padded);
    }

    static byte[] aesDec(byte[] key, byte[] data) throws Exception {
        Cipher c = Cipher.getInstance("AES/CBC/NoPadding");
        c.init(Cipher.DECRYPT_MODE, new SecretKeySpec(key, "AES"), new IvParameterSpec(IV));
        byte[] out = c.doFinal(data);
        if (out.length > 0) {
            int pad = out[out.length - 1] & 0xFF;
            if (pad >= 1 && pad <= 16 && pad <= out.length) {
                out = Arrays.copyOf(out, out.length - pad);
            }
        }
        return out;
    }

    static byte[] sha256(byte[] data) {
        try {
            return MessageDigest.getInstance("SHA-256").digest(data);
        } catch (Exception e) {
            throw new RuntimeException(e);
        }
    }

    byte[] buildFrame(int cmd1, int cmd2, byte[] payload, int chunkIndex, int chunkCount, byte[] useKey) throws Exception {
        byte[] body = concat(payload, crc32le(payload));
        if (useKey != null) {
            body = aesEnc(useKey, body);
        }
        byte[] frame = new byte[11 + body.length];
        frame[0] = (byte) 0xF5;
        put16be(frame, 1, body.length);
        put16be(frame, 3, cmd1);
        put16be(frame, 5, chunkCount);
        put16be(frame, 7, chunkIndex);
        put16be(frame, 9, cmd2);
        System.arraycopy(body, 0, frame, 11, body.length);
        return frame;
    }

    byte[] decode(Frame f) {
        byte[] body = f.body;
        if (f.encrypted && key != null && body.length > 0) {
            try {
                byte[] dec = aesDec(key, body);
                if (dec.length >= 4 && Arrays.equals(crc32le(Arrays.copyOf(dec, dec.length - 4)),
                        Arrays.copyOfRange(dec, dec.length - 4, dec.length))) {
                    return Arrays.copyOf(dec, dec.length - 4);
                }
                return dec;
            } catch (Exception ignored) {
            }
        }
        return body;
    }

    // ---- commands ----
    private void sendCmd(int cmd2, byte[] payload, byte[] useKey) throws Exception {
        byte[] frame = buildFrame(0xFFFF, cmd2, payload, 1, 1, useKey);
        transport.write(CMD_W, frame, true);
    }

    private String at(String cmd) {
        synchronized (shellBuf) {
            shellBuf.reset();
        }
        try {
            transport.write(SH_W, (cmd + "\r\n").getBytes(StandardCharsets.US_ASCII), true);
        } catch (Exception e) {
            return "";
        }
        long deadline = System.currentTimeMillis() + 6000;
        while (System.currentTimeMillis() < deadline && !cancelled) {
            String s;
            synchronized (shellBuf) {
                s = shellBuf.toString(StandardCharsets.ISO_8859_1);
            }
            if (s.contains("OK") || s.contains("ERROR")) {
                return s;
            }
            sleep(50);
        }
        synchronized (shellBuf) {
            return shellBuf.toString(StandardCharsets.ISO_8859_1);
        }
    }

    /** Fresh bind (cmf_watch.handshake): only needed when the watch has no authkey for us yet. */
    private boolean freshPair() throws Exception {
        String resp = at("AT GETSECRET");
        if (!resp.contains("OK")) {
            log("AT GETSECRET failed: " + resp.trim());
            return false;
        }
        String hexpart = resp.split("GETSECRET:")[resp.split("GETSECRET:").length - 1].split(",")[0].trim();
        byte[] secret = hex(hexpart);
        byte[] rnd1 = new byte[16];
        rnd.nextBytes(rnd1);
        byte[] signed1 = sha256(concat(rnd1, secret));
        byte[] pairResp = null;
        for (int attempt = 1; attempt <= 3 && pairResp == null && !cancelled; attempt++) {
            sendCmd(0x8047, concat(rnd1, signed1), null);
            Frame f = waitCmd(0x0048, 5000);
            if (f != null) {
                pairResp = decode(f);
            }
        }
        if (pairResp == null || pairResp.length < 48) {
            log("no AUTH_PAIR_REPLY (is the watch awake and unpaired?)");
            return false;
        }
        byte[] rnd2 = Arrays.copyOf(pairResp, 16);
        byte[] signed2 = Arrays.copyOfRange(pairResp, 16, 48);
        if (!Arrays.equals(signed2, sha256(concat(rnd2, secret)))) {
            log("watch signature mismatch - aborting");
            return false;
        }
        authkey = Arrays.copyOf(sha256(concat(concat(rnd1, rnd2), secret)), 16);
        key = authkey;
        log("paired, authkey saved");
        return true;
    }

    /** Reconnect handshake (ota_client.handshake): derives the session key from a stored authkey. */
    private boolean reconnect() throws Exception {
        key = authkey;
        sendCmd(0x8049, concat(new byte[]{(byte) 0xA5}, "CMF Watch Pro 2".getBytes(StandardCharsets.US_ASCII)), authkey);
        waitCmd(0x0049, 5000);
        byte[] nonce = null;
        for (int i = 0; i < 3 && nonce == null && !cancelled; i++) {
            sendCmd(0x804B, new byte[]{(byte) 0xA5}, authkey);
            Frame f = waitCmd(0x004C, 4000);
            if (f != null) {
                nonce = decode(f);
            }
        }
        if (nonce == null) {
            return false;
        }
        byte[] temp = concat(Arrays.copyOf(nonce, Math.min(nonce.length, 16)), authkey);
        key = Arrays.copyOf(sha256(temp), 16);
        sendCmd(0x804D, new byte[]{(byte) 0xA5}, key);
        waitCmd(0x0004, 4000);
        byte[] t = new byte[8];
        int now = (int) (System.currentTimeMillis() / 1000);
        t[0] = (byte) (now >>> 24); t[1] = (byte) (now >>> 16); t[2] = (byte) (now >>> 8); t[3] = (byte) now;
        int offMs = java.util.TimeZone.getDefault().getOffset(System.currentTimeMillis());
        t[4] = (byte) (offMs >>> 24); t[5] = (byte) (offMs >>> 16); t[6] = (byte) (offMs >>> 8); t[7] = (byte) offMs;
        sendCmd(0x8004, t, key);
        return true;
    }

    private void log(String s) {
        listener.onLog(s);
    }

    /** The whole install: pair if needed, reconnect, OTA. `image` is the full firmware file. */
    void install(byte[] image, byte[] storedAuthkey) {
        try {
            authkey = storedAuthkey;
            if (authkey == null) {
                log("First time: pairing with the watch (confirm on the watch if it asks) ...");
                if (!freshPair()) {
                    listener.onError("Pairing failed. Keep the watch unlocked and nearby, then try again.");
                    return;
                }
                listener.onDone("paired"); // activity saves the authkey from getAuthkey()
            }
            log("Connecting to the watch ...");
            if (!reconnect()) {
                log("Reconnect failed - pairing fresh and retrying ...");
                authkey = null;
                if (!freshPair()) {
                    listener.onError("Could not talk to the watch. Stay close to it and try again.");
                    return;
                }
                listener.onDone("paired");
                if (!reconnect()) {
                    listener.onError("Handshake failed after pairing. Try again.");
                    return;
                }
            }
            ota(image);
        } catch (Exception e) {
            if (!cancelled) {
                listener.onError("Install failed: " + e.getMessage());
            }
        }
    }

    byte[] getAuthkey() {
        return authkey;
    }

    private void ota(byte[] image) throws Exception {
        listener.onProgress(0, image.length, "Starting update ...");
        sendCmd(0x9052, new byte[]{(byte) 0xA5}, key);
        if (waitCmd(0xA052, 6000) == null) {
            transport.write(OTA_W, buildFrame(0xFFFF, 0x9052, new byte[]{(byte) 0xA5}, 1, 1, key), false);
            if (waitCmd(0xA052, 6000) == null) {
                listener.onError("The watch refused the update start (INIT1). Try again.");
                return;
            }
        }
        byte[] ver = hex("0100005a");
        transport.write(OTA_W, buildFrame(0xFFFF, 0x9040, ver, 1, 1, key), false);
        if (waitCmd(0xA040, 5000) == null) {
            sendCmd(0x9040, ver, key);
            if (waitCmd(0xA040, 5000) == null) {
                listener.onError("The watch refused the update (INIT2). It may have rebooted - try again.");
                return;
            }
        }
        listener.onProgress(0, image.length, "Sending update ... keep the app open and the watch nearby.");
        long idleDeadline = System.currentTimeMillis() + 120_000;
        int served = 0;
        while (!cancelled) {
            Frame f;
            synchronized (frames) {
                f = frames.poll();
            }
            if (f == null) {
                if (System.currentTimeMillis() > idleDeadline) {
                    listener.onError("The watch stopped asking for data. Keep it close and try again.");
                    return;
                }
                sleep(30);
                continue;
            }
            idleDeadline = System.currentTimeMillis() + 120_000;
            byte[] dec = decode(f);
            if (f.cmd2 == 0xA042) {
                if (dec.length < 8) {
                    continue;
                }
                long off = u32be(dec, 0);
                long len = u32be(dec, 4);
                if (off == 0 && len == 0) {
                    sendCmd(0x9041, new byte[]{(byte) 0xA5}, key);
                    listener.onDone("Update sent. The watch will install it and reboot - give it a minute.");
                    return;
                }
                served += serve(image, off, len);
                listener.onProgress(served, image.length, "Sending update ...");
            } else if (f.cmd2 == 0xA041 || f.cmd2 == 0xA043 || f.cmd2 == 0xA044) {
                String st = f.cmd2 == 0xA041 ? "installed (watch replied ok)" : "watch status " + Integer.toHexString(f.cmd2);
                sendCmd(0x9041, new byte[]{(byte) 0xA5}, key);
                listener.onDone("Update finished: " + st + ". The watch will reboot.");
                return;
            }
        }
    }

    private int serve(byte[] image, long off, long len) throws Exception {
        if (off >= image.length) {
            return 0;
        }
        int end = (int) Math.min(off + len, image.length);
        int n = Math.max(1, (end - (int) off + 223) / 224);
        int pos = (int) off;
        int idx = 1;
        while (pos < end) {
            int pieceLen = Math.min(224, end - pos);
            byte[] piece = Arrays.copyOfRange(image, pos, pos + pieceLen);
            transport.write(OTA_W, buildFrame(0xFFFF, 0x9042, piece, idx, n, null), false);
            pos += pieceLen;
            idx++;
        }
        return end - (int) off;
    }

    static long u32be(byte[] b, int off) {
        return ((long) (b[off] & 0xFF) << 24) | ((b[off + 1] & 0xFFL) << 16)
                | ((b[off + 2] & 0xFFL) << 8) | (b[off + 3] & 0xFFL);
    }

    static final class Frame {
        int cmd1, cmd2, count, index;
        byte[] body;
        boolean encrypted;
    }
}
