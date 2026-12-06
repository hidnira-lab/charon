package app.charon.v3

import android.content.Intent
import android.net.VpnService
import com.google.androidgamesdk.GameActivity

class MainActivity : GameActivity() {
    companion object {
        init {
            System.loadLibrary("charon_ui")
        }
        private const val VPN_CONSENT = 1
    }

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
