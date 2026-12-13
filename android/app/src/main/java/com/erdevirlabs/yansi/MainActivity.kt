package com.erdevirlabs.yansi

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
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
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.SeekBar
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
    private var update: Pair<String, String>? = null // (version, url)

    companion object {
        const val BG = 0xFF15171C.toInt()
        const val CARD = 0xFF1F2229.toInt()
        const val ACCENT = 0xFF4C8DFF.toInt()
        const val DIM = 0xFF9AA1AD.toInt()
        const val OK = 0xFF3DD68C.toInt()
        const val BAD = 0xFFFF5C5C.toInt()
    }

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = Store(this)
        window.statusBarColor = BG
        window.navigationBarColor = BG
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(18f), dp(18f), dp(18f), dp(24f)) }
        val scroll = ScrollView(this).apply { setBackgroundColor(BG); addView(list); fitsSystemWindows = true }
        setContentView(scroll)
        render()
        checkUpdate()
    }

    override fun onResume() {
        super.onResume()
        discover()
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, "device_name")?.takeIf { it.isNotBlank() } ?: "${Build.MANUFACTURER} ${Build.MODEL}"

    // ---- UI helpers ----
    private fun text(s: String, size: Float = 15f, color: Int = Color.WHITE, bold: Boolean = false) = TextView(this).apply {
        text = s; textSize = size; setTextColor(color); if (bold) typeface = Typeface.DEFAULT_BOLD
    }

    private fun card(): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(dp(14f), dp(12f), dp(14f), dp(12f))
        background = GradientDrawable().apply { cornerRadius = dp(12f).toFloat(); setColor(CARD) }
        layoutParams = LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(8f) }
    }

    private fun button(label: String, primary: Boolean = false, color: Int = Color.WHITE, onClick: () -> Unit) = Button(this).apply {
        text = label; isAllCaps = false; textSize = 14f
        setTextColor(if (primary) Color.WHITE else color)
        background = GradientDrawable().apply { cornerRadius = dp(8f).toFloat(); setColor(if (primary) ACCENT else 0xFF2A2E37.toInt()) }
        minHeight = dp(38f); minimumHeight = dp(38f)
        setPadding(dp(14f), 0, dp(14f), 0)
        setOnClickListener { onClick() }
        layoutParams = LinearLayout.LayoutParams(-2, dp(38f)).apply { marginStart = dp(8f) }
    }

    private fun section(s: String) {
        list.addView(text(s, 16f, bold = true).apply { setPadding(0, dp(18f), 0, dp(2f)) })
    }

    private fun row(left: View, vararg right: View): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        addView(left, LinearLayout.LayoutParams(0, -2, 1f))
        for (r in right) addView(r)
    }

    private fun render() {
        list.removeAllViews()
        list.addView(row(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(text("Yansi", 28f, bold = true))
            addView(text("control your Mac from here", 13f, DIM))
        }, button("Settings") { settingsDialog() }))
        update?.let { (v, url) ->
            list.addView(card().apply {
                addView(row(text("Yansi $v is available.", 14f), button("Download", true) {
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                }))
            })
        }
        banner?.let { (msg, err) ->
            list.addView(card().apply {
                background = GradientDrawable().apply { cornerRadius = dp(12f).toFloat(); setColor(if (err) 0x40FF5C5C else 0x403DD68C) }
                addView(text(msg, 14f))
                setOnClickListener { banner = null; render() }
            })
        }

        section("Your Macs")
        val hosts = store.hosts()
        if (hosts.isEmpty()) list.addView(card().apply { addView(text("No Macs yet. Pair one from the list below.", 14f, DIM)) })
        for (h in hosts) {
            val online = discovered.any { it.second == h.name || it.first.substringBefore(':') == h.addr.substringBefore(':') }
            list.addView(card().apply {
                addView(row(LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.VERTICAL
                    addView(text(h.name, 17f, bold = true))
                    addView(text(h.addr + if (online) "   online" else "", 12f, if (online) OK else DIM))
                }, button("Forget") { confirmForget(h) }, button("Connect", true) { connect(h) }))
            })
        }

        list.addView(row(text("Macs on this network", 16f, bold = true).apply { setPadding(0, dp(18f), 0, dp(2f)) },
            button(if (discovering) "Searching..." else "Refresh") { discover() }))
        val fresh = discovered.filter { d -> hosts.none { it.name == d.second || it.addr.substringBefore(':') == d.first.substringBefore(':') } }
        if (fresh.isEmpty()) {
            val msg = when {
                discovering -> "Looking for Macs running Yansi Host..."
                discovered.isEmpty() -> "No Mac found. Is Yansi Host running on the Mac, on the same Wi-Fi?"
                else -> "All Macs found here are already paired."
            }
            list.addView(card().apply { addView(text(msg, 14f, DIM)) })
        }
        for ((addr, name) in fresh) {
            list.addView(card().apply {
                addView(row(LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.VERTICAL
                    addView(text(name, 16f, bold = true))
                    addView(text(addr.substringBefore(':'), 12f, DIM))
                }, button("Pair", true) { pairDialog(name, addr) }))
            })
        }

        section("Add a Mac by address")
        val edit = EditText(this).apply {
            hint = "192.168.1.20"; setTextColor(Color.WHITE); setHintTextColor(DIM)
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
        }
        list.addView(card().apply {
            addView(row(edit, button("Pair") { val a = edit.text.toString().trim(); if (a.isNotEmpty()) pairDialog(a, a) }))
            addView(text("Use this when the Mac is not found automatically.", 12f, DIM))
        })

        section("How to use")
        list.addView(card().apply {
            addView(text(
                "Touch mode: tap = click, long press = right click, drag = drag, two fingers = scroll, " +
                "two-finger tap = right click, pinch = zoom.\n" +
                "Trackpad mode: move the cursor like a laptop touchpad, tap to click, tap then drag to drag.\n" +
                "The • • • handle at the top opens the toolbar: keyboard, copy, paste, mode, stats, disconnect.", 13f, DIM))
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
            .putExtra("addr", h.addr).putExtra("key", h.key).putExtra("deviceId", h.deviceId).putExtra("name", h.name))
    }

    private fun confirmForget(h: SavedHost) {
        AlertDialog.Builder(this)
            .setTitle("Forget ${h.name}?")
            .setMessage("You will need to pair again to connect.")
            .setPositiveButton("Forget") { _, _ -> store.saveHosts(store.hosts().filter { it.name != h.name }); render() }
            .setNegativeButton("Keep", null)
            .show()
    }

    private fun pairDialog(name: String, addr: String) {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(22f), dp(8f), dp(22f), 0) }
        box.addView(text("1. On the Mac, click the Yansi icon in the menu bar and choose Pair New Device.\n2. Type the 6-digit code it shows:", 14f))
        val code = EditText(this).apply {
            inputType = InputType.TYPE_CLASS_NUMBER
            filters = arrayOf(InputFilter.LengthFilter(6))
            textSize = 30f; gravity = Gravity.CENTER; typeface = Typeface.MONOSPACE; hint = "000000"
            setTextColor(Color.WHITE); setHintTextColor(DIM)
        }
        box.addView(code)
        val status = text("", 13f, BAD)
        box.addView(status)
        val dlg = AlertDialog.Builder(this)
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
                status.setTextColor(DIM); status.text = "Pairing..."
                Thread {
                    val r = JSONObject(Native.pair(addr, c, deviceName()))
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
                            val h = SavedHost(r.getString("name"), r.getString("addr"), r.getString("deviceId"), r.getString("key"))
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
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(22f), dp(8f), dp(22f), 0) }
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
        slider("Bitrate", 5, 80, store.bitrateMbps, " Mbit/s") { store.bitrateMbps = it }
        slider("Frame rate", 30, 120, store.fps, " fps") { store.fps = it }
        slider("Loss protection", 0, 50, store.fec, " %") { store.fec = it }
        box.addView(CheckBox(this).apply {
            text = "Trackpad mode (instead of touchscreen)"; setTextColor(Color.WHITE); isChecked = store.trackpad
            setOnCheckedChangeListener { _, c -> store.trackpad = c }
        })
        box.addView(CheckBox(this).apply {
            text = "Share copied text with the Mac"; setTextColor(Color.WHITE); isChecked = store.shareClipboard
            setOnCheckedChangeListener { _, c -> store.shareClipboard = c }
        })
        box.addView(text("This phone: ${deviceName()}\nYansi ${packageManager.getPackageInfo(packageName, 0).versionName}", 12f, DIM))
        AlertDialog.Builder(this).setTitle("Settings").setView(ScrollView(this).apply { addView(box) })
            .setPositiveButton("Done", null)
            .setNeutralButton("Check for updates") { _, _ -> checkUpdate(manual = true) }
            .show()
    }

    /** Asks GitHub for the latest release (no data about the user is sent). */
    private fun checkUpdate(manual: Boolean = false) {
        Thread {
            try {
                val c = URL("https://api.github.com/repos/serdevir91/yansi/releases/latest").openConnection() as HttpURLConnection
                c.connectTimeout = 5000; c.readTimeout = 5000
                c.setRequestProperty("Accept", "application/vnd.github+json")
                val j = JSONObject(c.inputStream.bufferedReader().readText())
                val tag = j.getString("tag_name").removePrefix("v")
                val cur = packageManager.getPackageInfo(packageName, 0).versionName ?: "0"
                val url = j.getString("html_url")
                ui.post {
                    if (newer(tag, cur)) { update = Pair(tag, url); render() }
                    else if (manual) { banner = Pair("Yansi is up to date ($cur).", false); render() }
                }
            } catch (_: Exception) {
                if (manual) ui.post { banner = Pair("Could not check for updates.", true); render() }
            }
        }.start()
    }

    private fun newer(a: String, b: String): Boolean {
        val x = a.split('.').map { it.toIntOrNull() ?: 0 }
        val y = b.split('.').map { it.toIntOrNull() ?: 0 }
        for (i in 0 until maxOf(x.size, y.size)) {
            val d = x.getOrElse(i) { 0 } - y.getOrElse(i) { 0 }
            if (d != 0) return d > 0
        }
        return false
    }
}
