package com.flint.installer;

import android.Manifest;
import android.app.Activity;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothGatt;
import android.bluetooth.BluetoothGattCallback;
import android.bluetooth.BluetoothGattCharacteristic;
import android.bluetooth.BluetoothGattDescriptor;
import android.bluetooth.BluetoothManager;
import android.bluetooth.BluetoothProfile;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanResult;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.ListView;
import android.widget.ProgressBar;
import android.widget.TextView;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** One screen: find the watch, tap Install, done. The firmware and the pairing live in
 *  WatchClient; this activity only does Android BLE plumbing and keeps the authkey. */
public class MainActivity extends Activity implements WatchClient.Listener {
    private static final String[] PERMS = Build.VERSION.SDK_INT >= 31
            ? new String[]{Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT}
            : new String[]{Manifest.permission.ACCESS_FINE_LOCATION};

    private final List<BluetoothDevice> watches = new ArrayList<>();
    private final Map<String, BluetoothGattCharacteristic> chars = new HashMap<>();
    private volatile BluetoothGatt gatt;
    private volatile WatchClient client;
    private TextView status;
    private ProgressBar bar;
    private Button installBtn;
    private BluetoothDevice chosen;

    private final BluetoothGattCallback gattCb = new GattCallback();

    private final class GattCallback extends BluetoothGattCallback {
        @Override
        public void onConnectionStateChange(BluetoothGatt g, int status, int newState) {
            if (newState == BluetoothProfile.STATE_CONNECTED) {
                MainActivity.this.onLog("connected, discovering services ...");
                g.discoverServices();
            } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                MainActivity.this.onLog("disconnected");
                if (client != null) {
                    client.cancel();
                }
                enableUi();
            }
        }

        @Override
        public void onServicesDiscovered(BluetoothGatt g, int status) {
            for (android.bluetooth.BluetoothGattService svc : g.getServices()) {
                for (BluetoothGattCharacteristic ch : svc.getCharacteristics()) {
                    chars.put(ch.getUuid().toString().toLowerCase(), ch);
                }
            }
            subscribe(WatchClient.CMD_N);
            subscribe(WatchClient.SH_N);
            subscribe(WatchClient.OTA_N);
            g.requestMtu(512);
            startInstall();
        }

        @Override
        public void onMtuChanged(BluetoothGatt g, int mtu, int status) {
            MainActivity.this.mtu = mtu;
        }

        private void subscribe(String uuid) {
            BluetoothGattCharacteristic ch = chars.get(uuid.toLowerCase());
            if (ch == null) {
                return;
            }
            gatt.setCharacteristicNotification(ch, true);
            BluetoothGattDescriptor cccd = ch.getDescriptor(UUID.fromString("00002902-0000-1000-8000-00805f9b34fb"));
            if (cccd != null) {
                if (Build.VERSION.SDK_INT >= 33) {
                    gatt.writeDescriptor(cccd, BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE);
                } else {
                    cccd.setValue(BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE);
                    gatt.writeDescriptor(cccd);
                }
            }
        }

        @Override
        public void onCharacteristicChanged(BluetoothGatt g, BluetoothGattCharacteristic ch, byte[] value) {
            if (client != null) {
                client.onNotify(ch.getUuid().toString(), value);
            }
        }

        @Override
        @SuppressWarnings("deprecation")
        public void onCharacteristicChanged(BluetoothGatt g, BluetoothGattCharacteristic ch) {
            if (client != null) {
                client.onNotify(ch.getUuid().toString(), ch.getValue());
            }
        }

        @Override
        public void onCharacteristicWrite(BluetoothGatt g, BluetoothGattCharacteristic ch, int status) {
            CountDownLatch latch = writeLatches.remove(ch.getUuid().toString().toLowerCase());
            if (latch != null) {
                latch.countDown();
            }
        }
    }

    private final Map<String, CountDownLatch> writeLatches = new HashMap<>();

    private final ScanCallback scanCb = new ScanCallback() {
        @Override
        public void onScanResult(int type, ScanResult result) {
            String foundName = result.getDevice().getName();
            if (foundName == null) {
                foundName = result.getScanRecord() != null ? result.getScanRecord().getDeviceName() : null;
            }
            final String name = foundName;
            if (name == null || !(name.contains("CMF Watch Pro 2") || name.contains("CMF Watch 3 Pro"))) {
                return;
            }
            BluetoothDevice dev = result.getDevice();
            synchronized (watches) {
                for (BluetoothDevice d : watches) {
                    if (d.getAddress().equals(dev.getAddress())) {
                        return;
                    }
                }
                watches.add(dev);
            }
            runOnUi(() -> {
                chosen = dev;
                ((TextView) findViewById(R.id.picked)).setText("Watch: " + name);
                ((Button) findViewById(R.id.install)).setEnabled(true);
            });
        }
    };

    private interface Ui {
        void run();
    }

    private void runOnUi(Ui ui) {
        runOnUiThread(ui::run);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.main);
        status = findViewById(R.id.status);
        bar = findViewById(R.id.bar);
        installBtn = findViewById(R.id.install);
        ((Button) findViewById(R.id.scan)).setOnClickListener(v -> startScan());
        installBtn.setOnClickListener(v -> connectAndInstall());
        for (String p : PERMS) {
            if (checkSelfPermission(p) != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(PERMS, 1);
                break;
            }
        }
        log("Turn off Nothing X's Bluetooth hold: close Nothing X while installing, so it cannot grab the watch.");
    }

    private void startScan() {
        synchronized (watches) {
            watches.clear();
        }
        BluetoothAdapter adapter = adapter();
        if (adapter == null || !adapter.isEnabled()) {
            log("Bluetooth is off - turn it on first.");
            return;
        }
        BluetoothLeScanner scanner = adapter.getBluetoothLeScanner();
        if (scanner == null) {
            log("Bluetooth scanning unavailable on this phone.");
            return;
        }
        log("Scanning for CMF watches ...");
        scanner.startScan(scanCb);
        new Thread(() -> {
            try {
                Thread.sleep(12_000);
            } catch (InterruptedException ignored) {
            }
            try {
                scanner.stopScan(scanCb);
            } catch (Exception ignored) {
            }
        }).start();
    }

    private BluetoothAdapter adapter() {
        BluetoothManager bm = (BluetoothManager) getSystemService(Context.BLUETOOTH_SERVICE);
        return bm != null ? bm.getAdapter() : null;
    }

    private void connectAndInstall() {
        if (chosen == null) {
            log("Scan first and pick your watch.");
            return;
        }
        installBtn.setEnabled(false);
        log("Connecting ...");
        gatt = chosen.connectGatt(this, false, gattCb);
    }

    private void startInstall() {
        final String mac = chosen.getAddress().replace(":", "");
        final SharedPreferences prefs = getSharedPreferences("flint", MODE_PRIVATE);
        client = new WatchClient(this);
        client.transport = (uuid, data, withResponse) -> {
            BluetoothGattCharacteristic ch = chars.get(uuid.toLowerCase());
            if (ch == null || gatt == null) {
                return;
            }
            // Android allows one outstanding GATT operation: serialize writes.
            CountDownLatch latch = new CountDownLatch(1);
            if (withResponse) {
                writeLatches.put(uuid.toLowerCase(), latch);
            }
            boolean ok = writeChunked(ch, data);
            if (withResponse) {
                try {
                    latch.await(3, TimeUnit.SECONDS);
                } catch (InterruptedException ignored) {
                }
                writeLatches.remove(uuid.toLowerCase());
            }
            if (!ok) {
                throw new RuntimeException("BLE write failed");
            }
        };
        new Thread(() -> {
            try {
                String model = chosen.getName() != null && chosen.getName().contains("3 Pro") ? "wp3" : "wp2";
                byte[] image = loadImage(model);
                String saved = prefs.getString("authkey_" + mac, null);
                client.install(image, saved != null ? WatchClient.hex(saved) : null);
            } catch (Exception e) {
                onError("Could not read the bundled firmware: " + e.getMessage());
            }
        }).start();
    }

    /** The patched app.bin rebuilt from assets: ranges.bin (raw bytes) + ranges.idx ("off len" lines).
     *  The ranges cover everything that differs from the stock app.bin; the gaps are bytes the stock
     *  already has, so they stay zero here. That is safe because the buffer is served to the watch as the
     *  new app.bin's ranges only: the watch pulls exactly the ranges it needs updated, and every byte it
     *  pulls lies inside a range (verified at build time: mismatches inside ranges = 0). */
    private byte[] loadImage(String model) throws Exception {
        byte[] idxBytes = readAsset(model + ".idx");
        byte[] blob = readAsset(model + ".bin");
        String[] lines = new String(idxBytes, StandardCharsets.US_ASCII).split("\n");
        int total = 0;
        for (String line : lines) {
            if (!line.trim().isEmpty()) {
                total = Math.max(total, Integer.parseInt(line.trim().split(" ")[0]) + Integer.parseInt(line.trim().split(" ")[1]));
            }
        }
        if (lines.length > 0) {
            String[] first = lines[0].trim().split(" ");
            if (!first[0].isEmpty()) {
                total = Math.max(total, Integer.parseInt(first[0]));
            }
        }
        byte[] image = new byte[total];
        ByteArrayOutputStream expect = new ByteArrayOutputStream();
        int at = 0;
        for (String line : lines) {
            if (line.trim().isEmpty()) {
                continue;
            }
            String[] p = line.trim().split(" ");
            int off = Integer.parseInt(p[0]);
            int len = Integer.parseInt(p[1]);
            System.arraycopy(blob, at, image, off, len);
            at += len;
        }
        return image;
    }

    private byte[] readAsset(String name) throws Exception {
        try (InputStream in = getAssets().open(name)) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[65536];
            int n;
            while ((n = in.read(buf)) > 0) {
                out.write(buf, 0, n);
            }
            return out.toByteArray();
        }
    }

    /** Writes one whole frame, splitting at the negotiated MTU if needed. Returns false on failure. */
    private volatile int mtu = 23;

    private boolean writeChunked(BluetoothGattCharacteristic ch, byte[] data) {
        int chunk = Math.max(1, mtu - 3);
        int off = 0;
        while (off < data.length) {
            int len = Math.min(chunk, data.length - off);
            byte[] piece = java.util.Arrays.copyOfRange(data, off, off + len);
            boolean ok;
            if (Build.VERSION.SDK_INT >= 33) {
                ok = gatt.writeCharacteristic(ch, piece, BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT)
                        == BluetoothGatt.GATT_SUCCESS;
            } else {
                synchronized (ch) {
                    ch.setValue(piece);
                    ok = gatt.writeCharacteristic(ch);
                }
            }
            if (!ok) {
                return false;
            }
            off += len;
        }
        return true;
    }

    private void enableUi() {
        runOnUiThread(() -> installBtn.setEnabled(chosen != null));
    }

    /** The status line (WatchClient.Listener.onLog, and the activity's own notes). */
    void log(String s) {
        onLog(s);
    }

    @Override
    public void onLog(String s) {
        runOnUiThread(() -> status.setText(s));
        android.util.Log.i("flint-install", s);
    }

    @Override
    public void onProgress(int done, int total, String stage) {
        runOnUiThread(() -> {
            bar.setMax(Math.max(1, total));
            bar.setProgress(done);
            status.setText(stage + " (" + (total == 0 ? 0 : done * 100 / total) + "%)");
        });
    }

    @Override
    public void onDone(String message) {
        runOnUiThread(() -> {
            status.setText(message);
            bar.setProgress(bar.getMax());
            enableUi();
        });
        if ("paired".equals(message) && client != null && client.getAuthkey() != null && chosen != null) {
            getSharedPreferences("flint", MODE_PRIVATE).edit()
                    .putString("authkey_" + chosen.getAddress().replace(":", ""), WatchClient.hex(client.getAuthkey()))
                    .apply();
        }
    }

    @Override
    public void onError(String message) {
        runOnUiThread(() -> {
            status.setText(message);
            enableUi();
        });
    }

    @Override
    protected void onDestroy() {
        if (client != null) {
            client.cancel();
        }
        if (gatt != null) {
            gatt.close();
        }
        super.onDestroy();
    }
}
