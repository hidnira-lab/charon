package app.charon.v3

import android.content.Intent
import android.net.VpnService
import android.os.ParcelFileDescriptor
import android.util.Log

/**
 * R5 probe: establishes the TUN like v2 (10.255.0.2/30, IPv4 default route,
 * DNS 1.1.1.1 and 8.8.8.8) and hands the fd to Rust, which runs Xray in this
 * process. Xray's sockets are protected through [protect], called from Rust.
 */
class CharonVpnService : VpnService() {
    companion object {
        const val STOP = "app.charon.v3.STOP"

        init {
            // This service runs in the ":vpn" process, which has no activity to load it.
            System.loadLibrary("charon_ui")
        }
    }

    private var tun: ParcelFileDescriptor? = null

    private external fun nativeStart(fd: Int, configPath: String): Boolean
    private external fun nativeStop()

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == STOP) {
            shutdown()
            stopSelf()
            return START_NOT_STICKY
        }
        if (tun == null) {
            val pfd = Builder()
                .setSession("Charon v3")
                .setMtu(1500)
                .addAddress("10.255.0.2", 30)
                .addRoute("0.0.0.0", 0)
                .addDnsServer("1.1.1.1")
                .addDnsServer("8.8.8.8")
                .establish()
            if (pfd == null) {
                Log.e("charon", "establish() returned null")
                return START_NOT_STICKY
            }
            tun = pfd
            val ok = nativeStart(pfd.fd, filesDir.resolve("xray.json").path)
            if (!ok) shutdown()
        }
        return START_NOT_STICKY
    }

    private fun shutdown() {
        if (tun != null) nativeStop()
        tun?.close()
        tun = null
    }

    override fun onRevoke() {
        shutdown()
        stopSelf()
    }

    override fun onDestroy() {
        shutdown()
        super.onDestroy()
    }
}
