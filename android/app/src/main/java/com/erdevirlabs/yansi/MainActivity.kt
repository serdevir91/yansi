package com.erdevirlabs.yansi

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageInstaller
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.text.InputFilter
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.Switch
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

class MainActivity : Activity() {
    private lateinit var store: Store
    private val ui = Handler(Looper.getMainLooper())
    private lateinit var list: LinearLayout
    private var discovered: List<Pair<String, String>> = emptyList() // (addr, name)
    private var discovering = false
    private var banner: Pair<String, Boolean>? = null
    private var update: Updater.Release? = null
    private var updateStatus: String? = null // download progress text
    private var pendingApk: java.io.File? = null // waiting for "install unknown apps"
    private var helpOpen = false

    companion object {
        const val BG = 0xFF0F1115.toInt()
        const val CARD = 0xFF1A1D24.toInt()
        const val CARD_HI = 0xFF232731.toInt()
        const val LINE = 0xFF2C313C.toInt()
        const val ACCENT = 0xFF4C8DFF.toInt()
        const val TEXT = 0xFFF1F3F7.toInt()
        const val DIM = 0xFF98A0AE.toInt()
        const val OK = 0xFF3DD68C.toInt()
        const val WARN = 0xFFFFB547.toInt()
        const val BAD = 0xFFFF6464.toInt()
    }

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = Store(this)
        window.statusBarColor = BG
        window.navigationBarColor = BG
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(20f), dp(20f), dp(20f), dp(32f)) }
        val scroll = ScrollView(this).apply { setBackgroundColor(BG); addView(list); fitsSystemWindows = true }
        setContentView(scroll)
        render()
        handleInstallStatus(intent)
        if (store.autoUpdate) checkUpdate()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleInstallStatus(intent)
    }

    override fun onResume() {
        super.onResume()
        pendingApk?.let { apk ->
            if (Build.VERSION.SDK_INT < 26 || packageManager.canRequestPackageInstalls()) { pendingApk = null; installApk(apk) }
        }
        render()
        discover()
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, "device_name")?.takeIf { it.isNotBlank() } ?: "${Build.MANUFACTURER} ${Build.MODEL}"

    // ---- UI helpers ----
    private fun text(s: String, size: Float = 15f, color: Int = TEXT, bold: Boolean = false) = TextView(this).apply {
        text = s; textSize = size; setTextColor(color); if (bold) typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        setLineSpacing(0f, 1.15f)
    }

    private fun rounded(color: Int, radius: Float, stroke: Int = 0) = GradientDrawable().apply {
        cornerRadius = dp(radius).toFloat(); setColor(color); if (stroke != 0) setStroke(dp(1f), stroke)
    }

    private fun card(top: Float = 10f): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(dp(16f), dp(14f), dp(16f), dp(14f))
        background = rounded(CARD, 16f, LINE)
        layoutParams = LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(top) }
    }

    private fun button(label: String, primary: Boolean = false, color: Int = TEXT, onClick: () -> Unit) = TextView(this).apply {
        text = label; textSize = 14f; gravity = Gravity.CENTER
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        setTextColor(if (primary) Color.WHITE else color)
        background = if (primary) rounded(ACCENT, 12f) else rounded(CARD_HI, 12f)
        setPadding(dp(18f), 0, dp(18f), 0)
        isClickable = true; isFocusable = true
        setOnClickListener { onClick() }
        layoutParams = LinearLayout.LayoutParams(-2, dp(42f)).apply { marginStart = dp(8f) }
    }

    /** Small coloured label: "On this network", "Anywhere", ... */
    private fun pill(label: String, color: Int) = TextView(this).apply {
        text = label; textSize = 11.5f; setTextColor(color)
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        background = rounded((color and 0x00FFFFFF) or 0x26000000, 20f)
        setPadding(dp(9f), dp(3f), dp(9f), dp(3f))
        layoutParams = LinearLayout.LayoutParams(-2, -2).apply { marginEnd = dp(6f); topMargin = dp(6f) }
    }

    private fun section(s: String, right: View? = null) {
        val t = text(s.uppercase(), 12f, DIM, bold = true).apply { letterSpacing = 0.08f }
        list.addView(LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(4f), dp(24f), 0, dp(2f))
            addView(t, LinearLayout.LayoutParams(0, -2, 1f))
            right?.let { addView(it) }
        })
    }

    private fun row(left: View, vararg right: View): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        addView(left, LinearLayout.LayoutParams(0, -2, 1f))
        for (r in right) addView(r)
    }

    private fun column(vararg v: View) = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; v.forEach { addView(it) } }

    private fun logo() = TextView(this).apply {
        text = "Y"; textSize = 22f; setTextColor(Color.WHITE); gravity = Gravity.CENTER
        typeface = Typeface.DEFAULT_BOLD
        background = GradientDrawable(GradientDrawable.Orientation.TL_BR, intArrayOf(0xFF6AA2FF.toInt(), 0xFF3A5BD9.toInt())).apply { cornerRadius = dp(14f).toFloat() }
        layoutParams = LinearLayout.LayoutParams(dp(46f), dp(46f)).apply { marginEnd = dp(14f) }
    }

    private fun render() {
        list.removeAllViews()
        list.addView(LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL
            addView(logo())
            addView(column(text("Yansi", 26f, bold = true), text("Your Mac, on this phone", 13f, DIM)), LinearLayout.LayoutParams(0, -2, 1f))
            addView(button("Settings") { settingsDialog() })
        })
        update?.let { r ->
            list.addView(card(16f).apply {
                background = rounded(0xFF1B2A45.toInt(), 16f, 0xFF2E4A7A.toInt())
                val info = column(text("Update available", 15f, bold = true), text(updateStatus ?: "Yansi ${r.version}", 13f, DIM))
                if (updateStatus != null) addView(info)
                else addView(row(info, button(if (r.apkUrl != null) "Update" else "Download", true) { startUpdate(r) }))
            })
        }
        banner?.let { (msg, err) ->
            list.addView(card(16f).apply {
                background = rounded(if (err) 0xFF3A1E22.toInt() else 0xFF17352A.toInt(), 16f, if (err) 0xFF6B2C33.toInt() else 0xFF26604A.toInt())
                addView(text(msg, 14f, if (err) 0xFFFFC2C2.toInt() else 0xFFB9F5D8.toInt()))
                setOnClickListener { banner = null; render() }
            })
        }

        section("Your Macs")
        val hosts = store.hosts().sortedByDescending { it.lastUsed }
        if (hosts.isEmpty()) list.addView(card().apply {
            addView(text("No Mac paired yet", 16f, bold = true))
            addView(text("Install Yansi Host on your Mac, then pair it from the list below.", 13f, DIM).apply { setPadding(0, dp(4f), 0, 0) })
        })
        for (h in hosts) {
            val here = discovered.any { it.second == h.name || (h.addr.isNotEmpty() && it.first.substringBefore(':') == h.addr.substringBefore(':')) }
            list.addView(card().apply {
                val pills = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    if (here) addView(pill("On this network", OK))
                    if (h.remoteId.isNotEmpty()) addView(pill("Anywhere", ACCENT))
                    else if (!here) addView(pill("Not found here", DIM))
                }
                addView(row(column(text(h.name, 18f, bold = true), pills),
                    button("Connect", true) { connect(h) }))
                addView(row(text(if (h.remoteId.isNotEmpty()) "Works at home and away" else "Connect once at home to enable access from anywhere", 12f, DIM),
                    TextView(this@MainActivity).apply {
                        text = "Forget"; textSize = 13f; setTextColor(DIM); setPadding(dp(12f), dp(10f), dp(4f), dp(4f))
                        setOnClickListener { confirmForget(h) }
                    }).apply { setPadding(0, dp(8f), 0, 0) })
            })
        }

        section("On this network", TextView(this).apply {
            text = if (discovering) "Searching..." else "Refresh"; textSize = 13f; setTextColor(ACCENT)
            setPadding(dp(12f), dp(6f), dp(6f), dp(6f)); setOnClickListener { discover() }
        })
        val fresh = discovered.filter { d -> hosts.none { it.name == d.second || (it.addr.isNotEmpty() && it.addr.substringBefore(':') == d.first.substringBefore(':')) } }
        if (fresh.isEmpty()) {
            val msg = when {
                discovering -> "Looking for Macs running Yansi Host..."
                discovered.isEmpty() -> "No Mac found. Is Yansi Host running on a Mac on this Wi-Fi?"
                else -> "Every Mac found here is already paired."
            }
            list.addView(card().apply { addView(text(msg, 14f, DIM)) })
        }
        for ((addr, name) in fresh) {
            list.addView(card().apply {
                addView(row(column(text(name, 17f, bold = true), text(addr.substringBefore(':'), 12f, DIM)),
                    button("Pair", true) { pairDialog(name, addr) }))
            })
        }

        section("Add a Mac")
        val edit = EditText(this).apply {
            hint = "IP address or Remote ID"; setTextColor(TEXT); setHintTextColor(DIM); textSize = 15f
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            background = rounded(BG, 12f, LINE); setPadding(dp(12f), dp(10f), dp(12f), dp(10f))
        }
        list.addView(card().apply {
            addView(row(edit, button("Pair") {
                val a = edit.text.toString().trim()
                if (a.isNotEmpty()) pairDialog(if (isRemoteId(a)) "your Mac" else a, a)
            }))
            addView(text("Use the IP address when the Mac is not found automatically. Away from home, use the Remote ID shown in Yansi Host under Remote access.", 12f, DIM).apply { setPadding(0, dp(8f), 0, 0) })
        })

        section("How to use", TextView(this).apply {
            text = if (helpOpen) "Hide" else "Show"; textSize = 13f; setTextColor(ACCENT)
            setPadding(dp(12f), dp(6f), dp(6f), dp(6f)); setOnClickListener { helpOpen = !helpOpen; render() }
        })
        if (helpOpen) list.addView(card().apply {
            for ((t, d) in listOf(
                "Touch mode" to "Tap = click. Double-tap = double-click. Touch, hold, then move = drag (long hold without moving = right click). Two fingers = scroll (flick to keep scrolling), two-finger tap = right click, pinch = zoom.",
                "Trackpad mode" to "Slide to move the pointer like a laptop touchpad. Tap = click, tap then slide = drag.",
                "Toolbar" to "Tap the handle at the top: keyboard, copy, paste, mode, fit, stats, disconnect.",
                "Copy and paste" to "Copy on the Mac and paste on the phone, or the other way round. Paste in the toolbar sends the phone clipboard and presses Cmd+V.",
                "Away from home" to "Paired Macs with the Anywhere label connect over the internet. Yansi tries a direct connection first; if that is not possible it uses a slower relay.",
            )) {
                addView(text(t, 14f, bold = true).apply { setPadding(0, dp(6f), 0, dp(2f)) })
                addView(text(d, 13f, DIM))
            }
        })
    }

    private fun discover() {
        if (discovering) return
        discovering = true
        render()
        Thread {
            val arr = JSONArray(Native.discover(1500))
            val found = List(arr.length()) { i -> arr.getJSONObject(i).let { Pair(it.getString("addr"), it.getString("name")) } }
            ui.post {
                discovering = false
                discovered = found
                // Paired Macs that moved to a new address (DHCP) follow it.
                val hosts = store.hosts()
                var changed = false
                for (h in hosts) {
                    val seen = found.filter { it.second == h.name }
                    if (seen.isNotEmpty() && seen.none { it.first.substringBefore(':') == h.addr.substringBefore(':') }) {
                        h.addr = seen[0].first; changed = true
                    }
                }
                if (changed) store.saveHosts(hosts)
                render()
            }
        }.start()
    }

    private fun connect(h: SavedHost) {
        h.lastUsed = System.currentTimeMillis() / 1000
        store.upsert(h)
        startActivity(Intent(this, StreamActivity::class.java)
            .putExtra("addr", h.addr).putExtra("remoteId", h.remoteId).putExtra("key", h.key)
            .putExtra("deviceId", h.deviceId).putExtra("name", h.name))
    }

    private fun confirmForget(h: SavedHost) {
        AlertDialog.Builder(this)
            .setTitle("Forget ${h.name}?")
            .setMessage("You will need to pair again to connect. You can also remove this phone in Yansi Host on the Mac.")
            .setPositiveButton("Forget") { _, _ -> store.saveHosts(store.hosts().filter { it.name != h.name }); render() }
            .setNegativeButton("Keep", null)
            .show()
    }

    private fun pairDialog(name: String, addr: String) {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(24f), dp(12f), dp(24f), 0) }
        box.addView(text("On the Mac, click the Yansi icon in the menu bar and choose Pair New Device. Type the 6-digit code it shows.", 14f))
        val code = EditText(this).apply {
            inputType = InputType.TYPE_CLASS_NUMBER
            filters = arrayOf(InputFilter.LengthFilter(6))
            textSize = 32f; gravity = Gravity.CENTER; typeface = Typeface.MONOSPACE; hint = "000000"; letterSpacing = 0.25f
            setTextColor(TEXT); setHintTextColor(0xFF4A505C.toInt())
        }
        box.addView(code)
        val status = text("", 13f, BAD)
        box.addView(status)
        val dlg = AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setTitle("Pair with $name")
            .setView(box)
            .setPositiveButton("Pair", null)
            .setNegativeButton("Cancel", null)
            .create()
        dlg.setOnShowListener {
            val ok = dlg.getButton(AlertDialog.BUTTON_POSITIVE)
            ok.setOnClickListener {
                val c = code.text.toString()
                if (c.length != 6) { status.text = "The code has 6 digits."; return@setOnClickListener }
                ok.isEnabled = false
                status.setTextColor(DIM); status.text = if (isRemoteId(addr)) "Pairing over the internet..." else "Pairing..."
                Thread {
                    val r = JSONObject(Native.pair(addr, c, deviceName(), store.relayUrl))
                    ui.post {
                        if (r.has("error")) {
                            ok.isEnabled = true
                            status.setTextColor(BAD)
                            val e = r.getString("error")
                            status.text = if (e.contains("wrong")) "Wrong code. Check the code on the Mac and try again."
                                else "Pairing failed. Make sure the Mac shows a pairing code. ($e)"
                            code.setText("")
                        } else {
                            dlg.dismiss()
                            val h = SavedHost(r.getString("name"), r.getString("addr"), r.getString("deviceId"), r.getString("key"),
                                remoteId = r.optString("remoteId", ""))
                            store.upsert(h)
                            banner = Pair("Paired with ${h.name}.", false)
                            render()
                            connect(h)
                        }
                    }
                }.start()
            }
        }
        dlg.show()
        code.requestFocus()
        dlg.window?.setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE)
    }

    private fun settingsDialog() {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(24f), dp(4f), dp(24f), dp(8f)) }
        fun head(s: String) = box.addView(text(s.uppercase(), 12f, DIM, bold = true).apply { letterSpacing = 0.08f; setPadding(0, dp(18f), 0, dp(4f)) })
        fun slider(label: String, min: Int, max: Int, value: Int, unit: String, set: (Int) -> Unit) {
            val t = text("$label: $value$unit", 14f)
            box.addView(t)
            box.addView(SeekBar(this).apply {
                this.max = max - min; progress = value - min
                setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                    override fun onProgressChanged(s: SeekBar, p: Int, fromUser: Boolean) { t.text = "$label: ${p + min}$unit"; set(p + min) }
                    override fun onStartTrackingTouch(s: SeekBar) {}
                    override fun onStopTrackingTouch(s: SeekBar) {}
                })
            })
        }
        fun toggle(label: String, value: Boolean, set: (Boolean) -> Unit) = box.addView(Switch(this).apply {
            text = label; textSize = 14f; setTextColor(TEXT); isChecked = value
            setPadding(0, dp(8f), 0, dp(8f))
            setOnCheckedChangeListener { _, c -> set(c) }
        })
        head("Picture")
        slider("Bitrate on Wi-Fi", 5, 80, store.bitrateMbps, " Mbit/s") { store.bitrateMbps = it }
        slider("Frame rate", 30, 120, store.fps, " fps") { store.fps = it }
        slider("Loss protection", 0, 50, store.fec, " %") { store.fec = it }
        head("Away from home")
        slider("Bitrate over the internet", 1, 40, store.remoteMbps, " Mbit/s") { store.remoteMbps = it }
        box.addView(text("Lowered automatically when the connection is weak.", 12f, DIM))
        val relay = EditText(this).apply {
            hint = "Own relay URL (optional)"; setText(store.relayUrl); textSize = 14f
            setTextColor(TEXT); setHintTextColor(DIM); inputType = InputType.TYPE_TEXT_VARIATION_URI
        }
        box.addView(relay)
        head("Control")
        toggle("Trackpad mode (instead of touchscreen)", store.trackpad) { store.trackpad = it }
        toggle("Share copied text with the Mac", store.shareClipboard) { store.shareClipboard = it }
        head("Updates")
        toggle("Check for updates when Yansi starts", store.autoUpdate) { store.autoUpdate = it }
        head("About")
        box.addView(text("This phone: ${deviceName()}\nYansi ${packageManager.getPackageInfo(packageName, 0).versionName}", 13f, DIM))
        AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert).setTitle("Settings").setView(ScrollView(this).apply { addView(box) })
            .setPositiveButton("Done") { _, _ -> store.relayUrl = relay.text.toString() }
            .setNeutralButton("Check for updates") { _, _ -> store.relayUrl = relay.text.toString(); checkUpdate(manual = true) }
            .show()
    }

    /** Asks GitHub for the latest release (no data about the user is sent). */
    private fun checkUpdate(manual: Boolean = false) {
        Thread {
            try {
                val r = Updater.latest()
                val cur = packageManager.getPackageInfo(packageName, 0).versionName ?: "0"
                ui.post {
                    if (Updater.newer(r.version, cur)) { update = r; render() }
                    else if (manual) { banner = Pair("Yansi is up to date ($cur).", false); render() }
                }
            } catch (_: Exception) {
                if (manual) ui.post { banner = Pair("Could not check for updates.", true); render() }
            }
        }.start()
    }

    private fun startUpdate(r: Updater.Release) {
        if (r.apkUrl == null) { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(r.page))); return }
        if (updateStatus != null) return
        updateStatus = "Downloading…"; render()
        Thread {
            try {
                val apk = Updater.download(this, r) { p ->
                    ui.post { updateStatus = if (p >= 0) "Downloading… $p %" else "Downloading…"; render() }
                }
                ui.post { updateStatus = "Installing…"; render(); installApk(apk) }
            } catch (e: Exception) {
                ui.post { updateStatus = null; banner = Pair("Update failed: ${e.message ?: "download error"}", true); render() }
            }
        }.start()
    }

    private fun installApk(apk: java.io.File) {
        if (Build.VERSION.SDK_INT >= 26 && !packageManager.canRequestPackageInstalls()) {
            // Android asks once per app: allow Yansi to install updates, then come back.
            pendingApk = apk
            updateStatus = null
            banner = Pair("Allow \"Install unknown apps\" for Yansi, then go back to finish the update.", false)
            render()
            startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")))
            return
        }
        try {
            Updater.install(this, apk)
        } catch (e: Exception) {
            updateStatus = null; banner = Pair("Update failed: ${e.message}", true); render()
        }
    }

    private fun handleInstallStatus(i: Intent?) {
        if (i?.action != Updater.ACTION_STATUS) return
        when (i.getIntExtra(PackageInstaller.EXTRA_STATUS, -999)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val confirm = if (Build.VERSION.SDK_INT >= 33) i.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
                    else i.getParcelableExtra(Intent.EXTRA_INTENT)
                confirm?.let { startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }
            PackageInstaller.STATUS_SUCCESS -> { updateStatus = null; render() }
            else -> {
                updateStatus = null
                val msg = i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "cancelled"
                banner = Pair("Update not installed: $msg", true); render()
            }
        }
        setIntent(Intent(this, MainActivity::class.java))
    }
}
