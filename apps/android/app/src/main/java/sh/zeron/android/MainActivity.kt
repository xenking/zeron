package sh.zeron.android

import android.os.Build
import android.os.Bundle
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import sh.zeron.android.ui.ZeronRoot

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { ZeronRoot() }
    }

    private val fastestModeId by lazy { fastestDisplayModeId() }
    private val releaseFastestMode = Runnable { preferDisplayMode(0) }

    override fun dispatchTouchEvent(ev: MotionEvent): Boolean {
        when (ev.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                window.decorView.removeCallbacks(releaseFastestMode)
                preferDisplayMode(fastestModeId)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL ->
                window.decorView.postDelayed(releaseFastestMode, 10_000)
        }
        return super.dispatchTouchEvent(ev)
    }

    private fun preferDisplayMode(id: Int) {
        if (window.attributes.preferredDisplayModeId != id) {
            window.attributes = window.attributes.apply { preferredDisplayModeId = id }
        }
    }

    private fun fastestDisplayModeId(): Int {
        @Suppress("DEPRECATION")
        val display = (if (Build.VERSION.SDK_INT >= 30) display else windowManager.defaultDisplay) ?: return 0
        val current = display.mode
        return display.supportedModes
            .filter { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight }
            .maxByOrNull { it.refreshRate }?.modeId ?: 0
    }
}
