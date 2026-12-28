package com.solidrt.app;

import android.content.Context;
import android.content.pm.PackageManager;
import android.net.Network;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import android.os.HandlerThread;
import android.util.Log;

import java.io.ByteArrayOutputStream;
import java.net.Inet6Address;
import java.net.InetAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

// Service discovery (ore discovery/android.rs; SolidRTContext's discovery*
// methods forward here): NsdManager with the application context. Every
// request has an id of ore's, which its answers carry; its listener is kept
// here by that id, because NsdManager stops a request by its listener, with
// the connection it runs on. Nothing here decides anything else, and nothing
// throws into native. The answers come on a thread of NsdManager.
final class SolidRTDiscovery {
    private static final String TAG = "SolidRT";

    // What a call answers (the same names in ore discovery/android.rs).
    private static final int STARTED = 0;
    private static final int NOT_ALLOWED = 1;
    private static final int FAILED = 2;

    // The events (the same names there).
    private static final int REGISTERED = 0;
    private static final int REGISTER_FAILED = 1;
    private static final int UNREGISTERED = 2;
    private static final int BROWSING = 3;
    private static final int BROWSE_ENDED = 4;
    private static final int FOUND = 5;
    private static final int LOST = 6;
    private static final int NO_RECORD = 7;
    private static final int NOT_WATCHED = 8;

    private static final int NO_ERROR = 0;
    private static final long NO_NETWORK = 0;
    // The most bytes of one string of a TXT record: its length is one byte.
    private static final int MAX_TXT_STRING = 255;

    // The most requests that run on one connection to the system before
    // Android 15: Android 12 refuses the next one (FAILURE_MAX_LIMIT). On
    // Android 15 two hundred run on one.
    private static final int MAX_REQUESTS = 10;

    // The name of the thread that each NsdManager has before Android 13.
    private static final String MANAGER_THREAD = "NsdManager";

    // A connection to the system, and the requests that run on it.
    private static final class Connection {
        final NsdManager manager;
        int requests;

        Connection(NsdManager manager) {
            this.manager = manager;
        }
    }

    // A request that runs: its listener, and its connection.
    private static final class Request {
        final Object listener;
        final Connection connection;

        Request(Object listener, Connection connection) {
            this.listener = listener;
            this.connection = connection;
        }
    }

    private static final Map<Long, Request> requests = new ConcurrentHashMap<>();
    // Guarded by the class.
    private static final List<Connection> connections = new ArrayList<>();
    // The connection of the resolves: see resolve().
    private static NsdManager resolver;

    private SolidRTDiscovery() {
    }

    private static native void nativeEvent(long id, int event, int code, String name, long network);

    private static native void nativeRecord(long id, String host, int port, byte[] txt, String[] addresses, int scope);

    // Whether watch() works here; resolve() is for where it does not.
    static boolean watches() {
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE;
    }

    private interface Call {
        void run(NsdManager manager) throws Exception;
    }

    // Start a request that runs until ended(id), on a connection with room.
    private static int start(Context context, long id, Object listener, Call call) {
        return answer(id, () -> {
            Connection connection = connection(context);
            requests.put(id, new Request(listener, connection));
            call.run(connection.manager);
        });
    }

    private interface Body {
        void run() throws Exception;
    }

    private static int answer(long id, Body body) {
        try {
            body.run();
            return STARTED;
        } catch (SecurityException e) {
            Log.w(TAG, "Discovery is not allowed: " + e);
            ended(id);
            return NOT_ALLOWED;
        } catch (Exception e) {
            Log.w(TAG, "Discovery failed: " + e);
            ended(id);
            return FAILED;
        }
    }

    // A connection with room for a request, which it counts.
    private static synchronized Connection connection(Context context) throws PackageManager.NameNotFoundException {
        boolean limited = Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM;
        for (Connection connection : connections) {
            if (!limited || connection.requests < MAX_REQUESTS) {
                connection.requests++;
                return connection;
            }
        }
        Connection connection = new Connection(connect(context));
        connections.add(connection);
        connection.requests++;
        return connection;
    }

    // A new connection: a NsdManager is one, and belongs to its Context.
    private static NsdManager connect(Context context) throws PackageManager.NameNotFoundException {
        NsdManager manager = context.createPackageContext(context.getPackageName(), 0).getSystemService(NsdManager.class);
        if (manager == null) {
            throw new IllegalStateException("No NsdManager");
        }
        return manager;
    }

    // The request is over: its connection has room again.
    private static void ended(long id) {
        Request request = requests.remove(id);
        if (request != null) {
            synchronized (SolidRTDiscovery.class) {
                request.connection.requests--;
            }
        }
    }

    // `name` "" is the name of the device.
    static int advertise(Context context, long id, String type, String name, int port, String[] keys, String[] values) {
        NsdManager.RegistrationListener listener = new NsdManager.RegistrationListener() {
            @Override
            public void onServiceRegistered(NsdServiceInfo info) {
                nativeEvent(id, REGISTERED, NO_ERROR, info.getServiceName(), NO_NETWORK);
            }

            @Override
            public void onRegistrationFailed(NsdServiceInfo info, int error) {
                ended(id);
                nativeEvent(id, REGISTER_FAILED, error, "", NO_NETWORK);
            }

            @Override
            public void onServiceUnregistered(NsdServiceInfo info) {
                ended(id);
                nativeEvent(id, UNREGISTERED, NO_ERROR, "", NO_NETWORK);
            }

            @Override
            public void onUnregistrationFailed(NsdServiceInfo info, int error) {
                ended(id);
                nativeEvent(id, UNREGISTERED, error, "", NO_NETWORK);
            }
        };
        return start(context, id, listener, manager -> {
            NsdServiceInfo info = info(type, name.isEmpty() ? deviceName(context) : name);
            info.setPort(port);
            for (int i = 0; i < keys.length; i++) {
                info.setAttribute(keys[i], values[i]);
            }
            manager.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener);
        });
    }

    static int browse(Context context, long id, String type) {
        NsdManager.DiscoveryListener listener = new NsdManager.DiscoveryListener() {
            @Override
            public void onDiscoveryStarted(String type) {
                nativeEvent(id, BROWSING, NO_ERROR, "", NO_NETWORK);
            }

            @Override
            public void onStartDiscoveryFailed(String type, int error) {
                over(error);
            }

            @Override
            public void onDiscoveryStopped(String type) {
                over(NO_ERROR);
            }

            @Override
            public void onStopDiscoveryFailed(String type, int error) {
                over(error);
            }

            private void over(int error) {
                ended(id);
                nativeEvent(id, BROWSE_ENDED, error, "", NO_NETWORK);
            }

            @Override
            public void onServiceFound(NsdServiceInfo info) {
                nativeEvent(id, FOUND, NO_ERROR, info.getServiceName(), network(info));
            }

            @Override
            public void onServiceLost(NsdServiceInfo info) {
                nativeEvent(id, LOST, NO_ERROR, info.getServiceName(), network(info));
            }
        };
        return start(context, id, listener, manager -> manager.discoverServices(type, NsdManager.PROTOCOL_DNS_SD, listener));
    }

    // Report the record of a service, and each change of it.
    static int watch(Context context, long id, String type, String name, long network) {
        NsdManager.ServiceInfoCallback callback = new NsdManager.ServiceInfoCallback() {
            @Override
            public void onServiceInfoCallbackRegistrationFailed(int error) {
                Log.w(TAG, "A service cannot be watched: NsdManager error " + error);
                ended(id);
                nativeEvent(id, NOT_WATCHED, error, "", NO_NETWORK);
            }

            @Override
            public void onServiceUpdated(NsdServiceInfo info) {
                record(id, info, info.getHostAddresses());
            }

            @Override
            public void onServiceLost() {
                nativeEvent(id, NO_RECORD, NO_ERROR, "", NO_NETWORK);
            }

            @Override
            public void onServiceInfoCallbackUnregistered() {
                ended(id);
            }
        };
        return start(context, id, callback, manager -> {
            NsdServiceInfo info = info(type, name);
            if (network != NO_NETWORK) {
                info.setNetwork(Network.fromNetworkHandle(network));
            }
            // In the thread of NsdManager: the answer is only posted on.
            manager.registerServiceInfoCallback(info, Runnable::run, callback);
        });
    }

    // Report the record of a service once. NsdManager runs one resolve at a
    // time, and one that gets no answer never ends. So the resolves have a
    // connection of their own, which resetResolver() leaves for a new one.
    static int resolve(Context context, long id, String type, String name) {
        NsdManager.ResolveListener listener = new NsdManager.ResolveListener() {
            @Override
            public void onServiceResolved(NsdServiceInfo info) {
                InetAddress host = info.getHost();
                record(id, info, host == null ? Collections.emptyList() : Collections.singletonList(host));
            }

            @Override
            public void onResolveFailed(NsdServiceInfo info, int error) {
                nativeEvent(id, NO_RECORD, error, "", NO_NETWORK);
            }
        };
        return answer(id, () -> resolver(context).resolveService(info(type, name), listener));
    }

    private static synchronized NsdManager resolver(Context context) throws PackageManager.NameNotFoundException {
        if (resolver == null) {
            resolver = connect(context);
        }
        return resolver;
    }

    // Leave the connection of a resolve that does not end. A NsdManager has
    // a thread and no call that ends it. But the system refuses a second
    // resolve beside the first at once, on that thread, which then ends.
    //
    // Only before Android 13, where the platform holds NsdManager. From 13 on
    // it comes with an update of the system, and a newer one refuses nothing
    // and answers on a thread that the whole process shares. There the thread
    // stays; `Names` asks a silent name a few times only, so they are few.
    static synchronized void resetResolver() {
        NsdManager left = resolver;
        resolver = null;
        if (left == null || Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            return;
        }
        NsdManager.ResolveListener last = new NsdManager.ResolveListener() {
            @Override
            public void onServiceResolved(NsdServiceInfo info) {
                endThread();
            }

            @Override
            public void onResolveFailed(NsdServiceInfo info, int error) {
                endThread();
            }

            private void endThread() {
                Thread thread = Thread.currentThread();
                if (thread instanceof HandlerThread && thread.getName().equals(MANAGER_THREAD)) {
                    ((HandlerThread) thread).quitSafely();
                }
            }
        };
        try {
            left.resolveService(info("_solidrt._tcp", "none"), last);
        } catch (RuntimeException e) {
            Log.i(TAG, "A resolver was left: " + e);
        }
    }

    // End a browse, a watch or a registration. The end of a browse and of a
    // registration is an event.
    static void stop(long id) {
        Request request = requests.get(id);
        if (request == null) {
            return;
        }
        Object listener = request.listener;
        NsdManager manager = request.connection.manager;
        try {
            if (listener instanceof NsdManager.RegistrationListener) {
                manager.unregisterService((NsdManager.RegistrationListener) listener);
            } else if (listener instanceof NsdManager.DiscoveryListener) {
                manager.stopServiceDiscovery((NsdManager.DiscoveryListener) listener);
            } else if (watches() && listener instanceof NsdManager.ServiceInfoCallback) {
                manager.unregisterServiceInfoCallback((NsdManager.ServiceInfoCallback) listener);
            }
        } catch (RuntimeException e) {
            // It ended by itself, just before.
            ended(id);
            Log.i(TAG, "Discovery had ended: " + e);
        }
    }

    private static NsdServiceInfo info(String type, String name) {
        NsdServiceInfo info = new NsdServiceInfo();
        info.setServiceName(name);
        info.setServiceType(type);
        return info;
    }

    // The name the person gave the device, else its model.
    private static String deviceName(Context context) {
        String name = android.provider.Settings.Global.getString(context.getContentResolver(),
                android.provider.Settings.Global.DEVICE_NAME);
        return name == null || name.isEmpty() ? Build.MODEL : name;
    }

    // The network a service was seen on, where Android tells.
    private static long network(NsdServiceInfo info) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || info.getNetwork() == null) {
            return NO_NETWORK;
        }
        return info.getNetwork().getNetworkHandle();
    }

    private static void record(long id, NsdServiceInfo info, List<InetAddress> hosts) {
        ByteArrayOutputStream txt = new ByteArrayOutputStream();
        for (Map.Entry<String, byte[]> attribute : info.getAttributes().entrySet()) {
            byte[] key = attribute.getKey().getBytes(StandardCharsets.UTF_8);
            byte[] value = attribute.getValue() == null ? new byte[0] : attribute.getValue();
            int length = key.length + 1 + value.length;
            if (length <= MAX_TXT_STRING) {
                txt.write(length);
                txt.write(key, 0, key.length);
                txt.write('=');
                txt.write(value, 0, value.length);
            }
        }
        int scope = 0;
        List<String> addresses = new ArrayList<>();
        for (InetAddress host : hosts) {
            String text = host.getHostAddress();
            int zone = text.indexOf('%');
            addresses.add(zone < 0 ? text : text.substring(0, zone));
            if (host instanceof Inet6Address && host.isLinkLocalAddress()) {
                scope = ((Inet6Address) host).getScopeId();
            }
        }
        // Android does not tell the host's name before Android 16.
        String host = Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA ? info.getHostname() : null;
        nativeRecord(id, host == null ? "" : host, info.getPort(), txt.toByteArray(), addresses.toArray(new String[0]), scope);
    }
}
