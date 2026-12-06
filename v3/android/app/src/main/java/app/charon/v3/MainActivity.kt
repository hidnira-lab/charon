package app.charon.v3

import android.content.Intent
import android.net.VpnService
import android.os.Bundle
import androidx.activity.OnBackPressedCallback
import com.google.androidgamesdk.GameActivity

class MainActivity : GameActivity() {
    companion object {
        init {
            System.loadLibrary("charon_ui")
        }
        private const val VPN_CONSENT = 1

        /** GameActivity's native side already started in this process. */
        private var nativeStarted = false
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        if (nativeStarted) {
            // A second activity in this process: super.onCreate would block the
            // main thread (the native side waits for an android_main that cannot
            // start while the first event loop lives), which ends in an ANR.
            // Open again in a fresh process instead (R8).
            android.util.Log.i("charon", "second activity in a live process: restarting fresh")
            startActivity(
                Intent(applicationContext, MainActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
            )
            Runtime.getRuntime().exit(0)
        }
        nativeStarted = true
        super.onCreate(savedInstanceState)
        // Back never finishes this activity: the key still reaches egui, which
        // closes its own views or calls moveToBack() at the root (R8).
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {}
        })
    }

    override fun onDestroy() {
        // winit 0.30 ignores onDestroy (its Android backend logs a TODO), so the
        // event loop never ends, GameActivity waits for it forever, and winit
        // cannot start a second loop in this process anyway. The UI process is
        // therefore disposable: leave it now, the next launch starts fresh (R8).
        // The VPN must not live in this process for that reason.
        android.util.Log.i("charon", "activity destroyed: ending the UI process")
        Runtime.getRuntime().exit(0)
    }

    /** Called from Rust when Back is pressed at the root view. */
    @Suppress("unused")
    fun moveToBack() = runOnUiThread { moveTaskToBack(true) }

    /** Called from Rust (R5 probe). Asks for VPN consent once, then starts the service. */
    @Suppress("unused")
    fun startVpn() = runOnUiThread {
        val consent = VpnService.prepare(this)
        if (consent != null) startActivityForResult(consent, VPN_CONSENT) else launchService()
    }

    @Suppress("unused")
    fun stopVpn() = runOnUiThread {
        startService(Intent(this, CharonVpnService::class.java).setAction(CharonVpnService.STOP))
    }

    @Deprecated("GameActivity has no ActivityResult API wiring in this probe")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == VPN_CONSENT && resultCode == RESULT_OK) launchService()
    }

    private fun launchService() {
        startService(Intent(this, CharonVpnService::class.java))
    }
}
