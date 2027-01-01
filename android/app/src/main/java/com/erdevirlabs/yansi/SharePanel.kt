package com.erdevirlabs.yansi

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import org.json.JSONObject

/** "This phone's screen" on the start screen: sharing on/off, pairing code, who may connect. */
class SharePanel(private val a: MainActivity) {
    private val box = LinearLayout(a).apply { orientation = LinearLayout.VERTICAL }
    private var countdown: TextView? = null
    private var shownCode: String? = null

    init { HostBridge.onChanged = { fill() } }

    fun close() { HostBridge.onChanged = null; HostBridge.ui.removeCallbacks(tick) }

    fun addTo(list: LinearLayout, section: (String) -> Unit) {
        section("This phone's screen")
        (box.parent as? LinearLayout)?.removeView(box)
        list.addView(box)
        fill()
    }

    /** The clipboard can only be read while Yansi is in front. */
    fun onFocus() {
        fill()
        if (HostBridge.sharing == null || !Store(a).shareClipboard) return
        val cm = a.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val t = try { cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(a)?.toString() } catch (_: Exception) { null }
        if (!t.isNullOrEmpty()) Native.hostClipboard(t)
    }

    private fun JSONObject.str(k: String) = optString(k, "").takeIf { it.isNotEmpty() && it != "null" }

    private fun fill() {
        if (a.isFinishing) return
        box.removeAllViews()
        countdown = null
        val s = HostBridge.status()
        val on = HostBridge.sharing != null
        val viewer = s.str("viewer")
        box.addView(a.card().apply {
            val state = when {
                viewer != null -> "$viewer is viewing this screen" + (s.str("viewerPath")?.takeIf { it.startsWith("internet") }?.let { ", over the $it" } ?: "")
                on -> "Sharing is on. Waiting for a paired device."
                else -> "Show this screen on a computer, phone or tablet."
            }
            addView(a.row(a.column(a.text(if (on) "Sharing this screen" else "Share this screen", 17f, bold = true),
                a.text(state, 13f, if (viewer != null) MainActivity.OK else MainActivity.DIM)),
                if (on) a.button("Stop", color = MainActivity.BAD) { ShareService.stop(a) } else a.button("Share", true) { askShare() }))
            s.str("error")?.takeIf { on }?.let { addView(a.text(it, 13f, MainActivity.BAD)) }
            if (viewer != null) addView(a.row(View(a), a.button("Disconnect $viewer") { Native.hostAction(Native.HOST_KICK) }).apply { setPadding(0, a.dp(10f), 0, 0) })
            if (on) code(this, s)
        })
        if (on && Control.SUPPORTED && !Control.enabled()) box.addView(a.card().apply {
            addView(a.row(a.column(a.text("Remote control is off", 15f, bold = true),
                a.text("Others can only watch. Turn it on to tap and type from the computer.", 13f, MainActivity.DIM)),
                a.button("Turn on") { explainControl() }))
        })
        val devices = s.optJSONArray("devices")
        if (devices != null && devices.length() > 0) box.addView(a.card().apply {
            addView(a.text("May open this screen while it is shared", 13f, MainActivity.DIM))
            for (i in 0 until devices.length()) {
                val d = devices.getJSONObject(i)
                addView(a.row(a.text(d.getString("name"), 15f), TextView(a).apply {
                    text = "Remove"; textSize = 13f; setTextColor(MainActivity.DIM); setPadding(a.dp(12f), a.dp(10f), a.dp(4f), a.dp(6f))
                    setOnClickListener {
                        AlertDialog.Builder(a, a.dialogTheme).setTitle("Remove ${d.getString("name")}?")
                            .setMessage("It can no longer open this screen until you pair it again.")
                            .setPositiveButton("Remove") { _, _ -> Native.hostRemoveDevice(d.getString("id")); fill() }
                            .setNegativeButton("Keep", null).show()
                    }
                }))
            }
        })
    }

    /** Pairing code as QR and digits, or the button that makes one. */
    private fun code(card: LinearLayout, s: JSONObject) {
        val code = s.str("code")
        shownCode = code
        HostBridge.ui.removeCallbacks(tick)
        if (code == null) {
            card.addView(a.row(a.text("New device?", 13f, MainActivity.DIM), a.button("Show pairing code") { Native.hostAction(Native.HOST_PAIR) }).apply { setPadding(0, a.dp(10f), 0, 0) })
            return
        }
        card.addView(LinearLayout(a).apply {
            orientation = LinearLayout.VERTICAL; gravity = Gravity.CENTER_HORIZONTAL; setPadding(0, a.dp(14f), 0, 0)
            qrBitmap(s.str("link") ?: "")?.let { bmp ->
                addView(ImageView(a).apply {
                    setImageDrawable(android.graphics.drawable.BitmapDrawable(a.resources, bmp).apply { isFilterBitmap = false; setAntiAlias(false) })
                    scaleType = ImageView.ScaleType.FIT_XY
                    contentDescription = "Pairing QR code"
                }, LinearLayout.LayoutParams(a.dp(220f), a.dp(220f)))
            }
            addView(a.text("Phone or tablet: scan this in Yansi. Computer: open Yansi, choose this phone and type", 13f, MainActivity.DIM).apply { gravity = Gravity.CENTER; setPadding(0, a.dp(10f), 0, 0) })
            addView(a.text("${code.take(3)} ${code.drop(3)}", 34f, bold = true).apply { letterSpacing = 0.08f; gravity = Gravity.CENTER })
            countdown = a.text("", 12f, MainActivity.DIM).also { it.gravity = Gravity.CENTER; addView(it) }
        })
        tick.run()
    }

    private val tick = object : Runnable {
        override fun run() {
            val v = countdown ?: return
            val s = HostBridge.status()
            if (s.str("code") != shownCode) { fill(); return }
            val n = s.optInt("secs")
            v.text = String.format("Code expires in %d:%02d", n / 60, n % 60)
            HostBridge.ui.postDelayed(this, 1000)
        }
    }

    /** One pixel per module plus the white border; the view scales it up without smoothing. */
    private fun qrBitmap(text: String): Bitmap? {
        val q = Native.qr(text)
        val n = q.substringBefore(':').toIntOrNull() ?: return null
        val bits = q.substringAfter(':')
        val b = Bitmap.createBitmap(n + 6, n + 6, Bitmap.Config.ARGB_8888)
        b.eraseColor(Color.WHITE)
        for (i in bits.indices) if (bits[i] == '1') b.setPixel(i % n + 3, i / n + 3, Color.BLACK)
        return b
    }

    private fun askShare() {
        if (Build.VERSION.SDK_INT >= 33 && a.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED)
            // The capture question follows when this one is answered.
            return a.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), NOTIFY)
        askCapture()
    }

    private fun askCapture() {
        val m = a.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        val i = if (Build.VERSION.SDK_INT >= 34) m.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay()) else m.createScreenCaptureIntent()
        @Suppress("DEPRECATION") a.startActivityForResult(i, CAPTURE)
    }

    /** Sharing works without the notification too. */
    fun onPermissionResult(req: Int) { if (req == NOTIFY) askCapture() }

    fun onActivityResult(req: Int, res: Int, data: Intent?) {
        if (req != CAPTURE || res != Activity.RESULT_OK || data == null) return
        a.startForegroundService(Intent(a, ShareService::class.java).putExtra("data", data))
    }

    private fun explainControl() {
        val restricted = if (Build.VERSION.SDK_INT >= 33) "\n\nIf Android says this setting is restricted: open App info of Yansi, tap the three dots, choose Allow restricted settings, then come back." else ""
        AlertDialog.Builder(a, a.dialogTheme).setTitle("Control this phone from other devices")
            .setMessage("Yansi uses Android's accessibility service to tap, swipe, press Back and Home, and type on this phone for the devices you paired, only while you share the screen. " +
                "It reads the text field you are typing in to do that. Nothing is collected or sent anywhere else.\n\nIn the next screen choose Yansi remote control and turn it on." + restricted)
            .setPositiveButton("Agree and continue") { _, _ -> Control.openSettings(a) }
            .setNeutralButton("App info") { _, _ -> a.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.parse("package:${a.packageName}"))) }
            .setNegativeButton("Not now", null).show()
    }

    private companion object { const val CAPTURE = 42; const val NOTIFY = 43 }
}
