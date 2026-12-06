package app.charon.v3

import com.google.androidgamesdk.GameActivity

class MainActivity : GameActivity() {
    companion object {
        init {
            System.loadLibrary("charon_ui")
        }
    }
}
