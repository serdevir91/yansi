package com.erdevirlabs.yansi

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Log
import org.json.JSONObject

/** Mouse, keyboard and text from a viewer. Implemented by the accessibility service (github build). */
interface RemoteControl {
    /** x, y in 0..1 of the screen. */
    fun move(x: Float, y: Float)
    fun button(button: Int, down: Boolean)
    /** Wheel lines, or pixels of a touchpad. */
    fun scroll(dx: Float, dy: Float, pixels: Boolean)
    /** macOS key code, as every Yansi viewer sends. */
    fun key(code: Int, down: Boolean)
    fun text(s: String)
    fun releaseAll()
    fun toggleKeyboard()
}

/** Calls from the Rust host (platform/android/mod.rs `Op`, keep the numbers in step). Any thread. */
object HostBridge {
    @Volatile var sharing: ShareService? = null
    @Volatile var control: RemoteControl? = null
    /** Sharing state, pairing or device list changed (called on the main thread). */
    var onChanged: (() -> Unit)? = null
    val ui = Handler(Looper.getMainLooper())
    private lateinit var app: Context
    private val changed = Runnable { onChanged?.invoke(); sharing?.updateNotification() }

    fun init(ctx: Context) {
        if (::app.isInitialized) return
        app = ctx.applicationContext
        Native.hostInit(app.filesDir.resolve("host").path, deviceName(app))
    }

    fun deviceName(ctx: Context): String =
        Settings.Global.getString(ctx.contentResolver, "device_name")?.takeIf { it.isNotBlank() } ?: "${Build.MANUFACTURER} ${Build.MODEL}"

    fun status() = JSONObject(Native.hostStatus())

    fun call(op: Int, a: Int, b: Int, x: Float, y: Float, s: String?): Long {
        try {
            when (op) {
                1 -> return sharing?.screenSize()?.let { (w, h) -> (w.toLong() shl 32) or h.toLong() } ?: 0
                2 -> return if (sharing?.startEncoder(a, b, x.toInt(), y.toInt()) == true) 1 else 0
                3 -> sharing?.stopEncoder()
                4 -> sharing?.keyframe()
                5 -> sharing?.bitrate(a)
                6 -> control?.move(x, y)
                7 -> control?.button(a, b != 0)
                8 -> control?.scroll(x, y, a != 0)
                9 -> control?.key(a, b != 0)
                10 -> s?.let { control?.text(it) }
                11 -> control?.releaseAll()
                12 -> s?.let { t -> ui.post {
                    (app.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("Yansi", t))
                } }
                // At most one redraw per burst of changes.
                13 -> { ui.removeCallbacks(changed); ui.postDelayed(changed, 60) }
                14 -> return if (s != null && saveOffer(s)) 1 else 0
                15 -> control?.toggleKeyboard()
                16 -> sharing?.viewing(a != 0)
            }
        } catch (e: Exception) {
            Log.w("yansi", "host call $op", e)
        }
        return 0
    }

    /** A device that scanned our code lets us open its screen: keep it like any paired device. */
    private fun saveOffer(link: String): Boolean {
        val o = JSONObject(Native.readLink(link))
        if (!o.has("key")) return false
        Store(app).upsert(SavedHost(o.getString("name"), o.optString("addr"), o.getString("deviceId"), o.getString("key"), remoteId = o.optString("remoteId")))
        return true
    }
}
