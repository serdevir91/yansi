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

class MainActivity : Activity(), ExtrasHost {
    private lateinit var store: Store
    private val ui = Handler(Looper.getMainLooper())
    private lateinit var list: LinearLayout
    private var discovered: List<Pair<String, String>> = emptyList() // (addr, name)
    private var discovering = false
    private var banner: Pair<String, Boolean>? = null
    private lateinit var updates: AppUpdates
    private lateinit var supporter: Supporter
    private var helpOpen = false
    private lateinit var share: SharePanel

    /** Current colours, set by [Palette.apply] (theme + accent). */
    companion object {
        private const val SCAN = 41
        var BG = 0xFF0F1115.toInt()
        var CARD = 0xFF1A1D24.toInt()
        var CARD_HI = 0xFF232731.toInt()
        var LINE = 0xFF2C313C.toInt()
        var ACCENT = 0xFF4C8DFF.toInt()
        var TEXT = 0xFFF1F3F7.toInt()
        var DIM = 0xFF98A0AE.toInt()
        var OK = 0xFF3DD68C.toInt()
        var WARN = 0xFFFFB547.toInt()
        var BAD = 0xFFFF6464.toInt()
    }

    internal val dialogTheme get() =
        if (Palette.light) android.R.style.Theme_DeviceDefault_Light_Dialog_Alert else android.R.style.Theme_DeviceDefault_Dialog_Alert

    /** Translucent tint of a colour, for banners and pills. */
    internal fun tint(c: Int, alpha: Int) = (c and 0x00FFFFFF) or (alpha shl 24)

    override fun refresh() { if (!isFinishing) render() }
    override fun showBanner(msg: String, err: Boolean) { banner = Pair(msg, err); refresh() }

    internal fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = Store(this)
        Palette.apply(this, store)
        window.statusBarColor = BG
        window.navigationBarColor = BG
        @Suppress("DEPRECATION")
        if (Palette.light) window.decorView.systemUiVisibility =
            View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or (if (Build.VERSION.SDK_INT >= 26) View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR else 0)
        if (demo) store.saveHosts(listOf(
            SavedHost("Studio MacBook Pro", "192.168.1.20:9300", "demo", "demo", 2, "a".repeat(64)),
            SavedHost("Office PC", "", "demo", "demo", 1, "b".repeat(64))))
        HostBridge.init(this)
        share = SharePanel(this)
        updates = AppUpdates(this, this)
        supporter = Supporter(this, this, store)
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(20f), dp(20f), dp(20f), dp(32f)) }
        val scroll = ScrollView(this).apply { setBackgroundColor(BG); addView(list); fitsSystemWindows = true }
        setContentView(scroll)
        render()
        if (savedInstanceState == null) pairIntent(intent)
        updates.onIntent(intent)
        if (store.autoUpdate) updates.check(false)
    }

    /** A pairing code scanned with the phone's own camera app. */
    private fun pairIntent(i: Intent?) {
        val link = i?.takeIf { it.action == Intent.ACTION_VIEW }?.dataString ?: return
        linkDialog(link, scanned = false)
    }

    private fun scan() = @Suppress("DEPRECATION") startActivityForResult(Intent(this, ScanActivity::class.java), SCAN)

    override fun onRequestPermissionsResult(req: Int, p: Array<out String>, r: IntArray) {
        super.onRequestPermissionsResult(req, p, r)
        share.onPermissionResult(req)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(req: Int, res: Int, data: Intent?) {
        if (req == SCAN) {
            val link = data?.getStringExtra("text")
            if (res == RESULT_OK && link != null) linkDialog(link, scanned = true)
            else data?.getStringExtra("error")?.let { showBanner(it, true) }
        } else share.onActivityResult(req, res, data)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) share.onFocus()
    }

    override fun onDestroy() {
        share.close()
        updates.close()
        supporter.close()
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        pairIntent(intent)
        updates.onIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        updates.onResume()
        render()
        discover()
        // One review prompt, after the third successful connection (back from a session).
        if (store.sessions >= 3 && !store.reviewAsked) { store.reviewAsked = true; Rating.ask(this) }
    }

    private fun deviceName() = HostBridge.deviceName(this)

    // ---- UI helpers ----
    internal fun text(s: String, size: Float = 15f, color: Int = TEXT, bold: Boolean = false) = TextView(this).apply {
        text = s; textSize = size; setTextColor(color); if (bold) typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        setLineSpacing(0f, 1.15f)
    }

    internal fun rounded(color: Int, radius: Float, stroke: Int = 0) = GradientDrawable().apply {
        cornerRadius = dp(radius).toFloat(); setColor(color); if (stroke != 0) setStroke(dp(1f), stroke)
    }

    internal fun card(top: Float = 10f): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(dp(16f), dp(14f), dp(16f), dp(14f))
        background = rounded(CARD, 16f, LINE)
        layoutParams = LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(top) }
    }

    internal fun button(label: String, primary: Boolean = false, color: Int = TEXT, onClick: () -> Unit) = TextView(this).apply {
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
    internal fun pill(label: String, color: Int) = TextView(this).apply {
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

    internal fun row(left: View, vararg right: View): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        addView(left, LinearLayout.LayoutParams(0, -2, 1f))
        for (r in right) addView(r)
    }

    internal fun column(vararg v: View) = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; v.forEach { addView(it) } }

    private fun logo() = TextView(this).apply {
        text = "Y"; textSize = 22f; setTextColor(Color.WHITE); gravity = Gravity.CENTER
        typeface = Typeface.DEFAULT_BOLD
        background = GradientDrawable(GradientDrawable.Orientation.TL_BR, intArrayOf(ACCENT, blend(ACCENT, 0xFF000000.toInt(), 0.3f))).apply { cornerRadius = dp(14f).toFloat() }
        layoutParams = LinearLayout.LayoutParams(dp(46f), dp(46f)).apply { marginEnd = dp(14f) }
    }

    internal fun blend(a: Int, b: Int, t: Float): Int {
        fun ch(sh: Int) = ((((a shr sh) and 0xFF) * (1 - t)) + (((b shr sh) and 0xFF) * t)).toInt() shl sh
        return 0xFF000000.toInt() or ch(16) or ch(8) or ch(0)
    }

    private fun render() {
        list.removeAllViews()
        list.addView(LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL
            addView(logo())
            val title = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL
                addView(text("Yansi", 26f, bold = true))
                if (Supporter.SOLD && supporter.owned) addView(pill("Supporter", ACCENT).apply {
                    (layoutParams as LinearLayout.LayoutParams).apply { marginStart = dp(8f); topMargin = 0 }
                })
            }
            addView(column(title, text("Any screen, on any device", 13f, DIM)), LinearLayout.LayoutParams(0, -2, 1f))
            addView(button("Settings") { settingsDialog() })
        })
        val upd = updates.status ?: updates.available
        if (upd != null) {
            list.addView(card(16f).apply {
                background = rounded(blend(CARD, ACCENT, 0.14f), 16f, tint(ACCENT, 0x66))
                val info = column(text("Update available", 15f, bold = true), text(upd, 13f, DIM))
                if (updates.status != null) addView(info)
                else addView(row(info, button(updates.actionLabel, true) { updates.start() }))
            })
        }
        banner?.let { (msg, err) ->
            val c = if (err) BAD else OK
            list.addView(card(16f).apply {
                background = rounded(blend(CARD, c, 0.14f), 16f, tint(c, 0x66))
                addView(text(msg, 14f, TEXT))
                setOnClickListener { banner = null; render() }
            })
        }

        list.addView(card(16f).apply {
            addView(row(column(text("Connect a device", 16f, bold = true), text("Scan the QR code it shows. One scan pairs both ways.", 13f, DIM)),
                button("Scan QR code", true) { scan() }))
        })

        section("Your devices")
        val hosts = store.hosts().sortedByDescending { it.lastUsed }
        if (hosts.isEmpty()) list.addView(card().apply {
            addView(text("Nothing paired yet", 16f, bold = true))
            addView(text("Computer: install Yansi Host (erdevirlabs.com/apps/yansi), choose Pair New Device and scan its code. Phone or tablet: open Yansi there and tap Share this screen.", 13f, DIM).apply { setPadding(0, dp(4f), 0, 0) })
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

        share.addTo(list) { s -> section(s) }

        section("On this network", TextView(this).apply {
            text = if (discovering) "Searching..." else "Refresh"; textSize = 13f; setTextColor(ACCENT)
            setPadding(dp(12f), dp(6f), dp(6f), dp(6f)); setOnClickListener { discover() }
        })
        val fresh = discovered.filter { d -> hosts.none { it.name == d.second || (it.addr.isNotEmpty() && it.addr.substringBefore(':') == d.first.substringBefore(':')) } }
        if (fresh.isEmpty()) {
            val msg = when {
                discovering -> "Looking for computers and phones..."
                discovered.isEmpty() -> "Nothing found. Start Yansi Host on a computer, or Share this screen on another phone, on this Wi-Fi."
                else -> "Every device found here is already paired."
            }
            list.addView(card().apply { addView(text(msg, 14f, DIM)) })
        }
        for ((addr, name) in fresh) {
            list.addView(card().apply {
                addView(row(column(text(name, 17f, bold = true), text(addr.substringBefore(':'), 12f, DIM)),
                    button("Pair", true) { pairDialog(name, addr) }))
            })
        }

        section("Add by address")
        val edit = EditText(this).apply {
            hint = "IP address or Remote ID"; setTextColor(TEXT); setHintTextColor(DIM); textSize = 15f
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            background = rounded(BG, 12f, LINE); setPadding(dp(12f), dp(10f), dp(12f), dp(10f))
        }
        list.addView(card().apply {
            addView(row(edit, button("Pair") {
                val a = edit.text.toString().trim()
                if (a.isNotEmpty()) pairDialog(if (isRemoteId(a)) "your device" else a, a)
            }))
            addView(text("For a device that is not found automatically. Away from home, use the Remote ID shown in Yansi Host under Remote access.", 12f, DIM).apply { setPadding(0, dp(8f), 0, 0) })
        })

        section("How to use", TextView(this).apply {
            text = if (helpOpen) "Hide" else "Show"; textSize = 13f; setTextColor(ACCENT)
            setPadding(dp(12f), dp(6f), dp(6f), dp(6f)); setOnClickListener { helpOpen = !helpOpen; render() }
        })
        if (helpOpen) list.addView(card().apply {
            for ((t, d) in listOf(
                "Computer on this phone" to "Scan the QR code of Yansi Host on the computer, then tap Connect.",
                "This phone on a computer" to "Tap Share this screen below. On the computer open Yansi: the phone is in the list (a computer whose code you scanned needs no code). Right click = Back, middle click = Home.",
                "Phone to phone" to "Share the screen on one phone and scan its code with the other.",
                "Touch mode" to "Tap = click. Double-tap = double-click. Touch, hold, then move = drag (long hold without moving = right click). Two fingers = scroll (flick to keep scrolling), two-finger tap = right click, pinch = zoom.",
                "Trackpad mode" to "Slide to move the pointer like a laptop touchpad. Tap = click, tap then slide = drag.",
                "Toolbar" to "Tap the handle at the top: keyboard, copy, paste, mode, fit, stats, disconnect.",
                "Copy and paste" to "Copy on the computer and paste on the phone, or the other way round. Paste in the toolbar sends the phone clipboard and presses Cmd+V (Ctrl+V on Windows).",
                "Away from home" to "Paired computers with the Anywhere label connect over the internet. Yansi tries a direct connection first; if that is not possible it uses a slower relay.",
            )) {
                addView(text(t, 14f, bold = true).apply { setPadding(0, dp(6f), 0, dp(2f)) })
                addView(text(d, 13f, DIM))
            }
        })
    }

    /** Debug builds only: `--ez demo true` shows made-up computers for store screenshots. */
    private val demo get() = BuildConfig.DEBUG && intent?.getBooleanExtra("demo", false) == true

    private fun discover() {
        if (demo) { discovered = listOf("192.168.1.20:9300" to "Studio MacBook Pro", "192.168.1.42:9300" to "Living Room iMac"); render(); return }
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
        AlertDialog.Builder(this, dialogTheme)
            .setTitle("Forget ${h.name}?")
            .setMessage("You will need to pair again to connect. You can also remove this phone on the other device.")
            .setPositiveButton("Forget") { _, _ -> store.saveHosts(store.hosts().filter { it.name != h.name }); render() }
            .setNegativeButton("Keep", null)
            .show()
    }

    private fun paired(r: JSONObject) {
        val h = store.upsert(SavedHost(r.getString("name"), r.getString("addr"), r.getString("deviceId"), r.getString("key"),
            remoteId = r.optString("remoteId", "")))
        banner = Pair("Paired with ${h.name}." + if (r.optBoolean("both")) " It can open this phone's screen while you share it." else "", false)
        render()
        connect(h)
    }

    private fun bothWays(name: String) = android.widget.CheckBox(this).apply {
        text = "Also let $name open this phone's screen, only while I share it"
        textSize = 13f; setTextColor(TEXT); isChecked = true
    }

    /** After a scan: say who it is, then pair without typing anything. */
    private fun linkDialog(link: String, scanned: Boolean) {
        val info = JSONObject(Native.readLink(link))
        if (info.has("error")) { showBanner("This code cannot be used: ${info.getString("error")}.", true); return }
        val name = info.getString("name")
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(24f), dp(12f), dp(24f), 0) }
        box.addView(text("You will see and control $name from this phone. Only pair with your own devices.", 14f))
        // A link from outside the app (a web page, a message) must not preselect access to this phone.
        val both = bothWays(name).also { it.isChecked = scanned; box.addView(it) }
        val status = text("", 13f, DIM).apply { setPadding(0, dp(8f), 0, 0) }
        box.addView(status)
        val dlg = AlertDialog.Builder(this, dialogTheme).setTitle("Pair with $name?").setView(box)
            .setPositiveButton("Pair", null).setNegativeButton("Cancel", null).create()
        dlg.setOnShowListener {
            val ok = dlg.getButton(AlertDialog.BUTTON_POSITIVE)
            ok.setOnClickListener {
                ok.isEnabled = false
                status.setTextColor(DIM); status.text = "Pairing..."
                Thread {
                    val r = JSONObject(Native.pair(link, "", deviceName(), store.relayUrl, both.isChecked))
                    ui.post {
                        if (isFinishing) return@post
                        if (r.has("error")) {
                            ok.isEnabled = true
                            status.setTextColor(BAD)
                            status.text = "Pairing failed. The code works for 2 minutes: show a new one and scan again. (${r.getString("error")})"
                        } else { dlg.dismiss(); paired(r) }
                    }
                }.start()
            }
        }
        dlg.show()
    }

    private fun pairDialog(name: String, addr: String) {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(24f), dp(12f), dp(24f), 0) }
        box.addView(text("Computer: click the Yansi Host icon (menu bar on a Mac, tray on Windows) and choose Pair New Device. Phone: tap Share this screen in Yansi. Type the 6-digit code it shows.", 14f))
        val code = EditText(this).apply {
            inputType = InputType.TYPE_CLASS_NUMBER
            filters = arrayOf(InputFilter.LengthFilter(6))
            textSize = 32f; gravity = Gravity.CENTER; typeface = Typeface.MONOSPACE; hint = "000000"; letterSpacing = 0.25f
            setTextColor(TEXT); setHintTextColor(tint(DIM, 0x80))
        }
        box.addView(code)
        val status = text("", 13f, BAD)
        box.addView(status)
        val both = bothWays("the other device").also { box.addView(it) }
        val dlg = AlertDialog.Builder(this, dialogTheme)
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
                    val r = JSONObject(Native.pair(addr, c, deviceName(), store.relayUrl, both.isChecked))
                    ui.post {
                        if (r.has("error")) {
                            ok.isEnabled = true
                            status.setTextColor(BAD)
                            val e = r.getString("error")
                            status.text = if (e.contains("wrong code")) "Wrong code. Check the code on the other device and try again."
                                else "Pairing failed. Make sure the other device shows a pairing code. ($e)"
                            code.setText("")
                        } else {
                            dlg.dismiss()
                            paired(r)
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
        toggle("Share copied text with the computer", store.shareClipboard) { store.shareClipboard = it }
        var dlg: AlertDialog? = null
        fun close(after: () -> Unit) { store.relayUrl = relay.text.toString(); dlg?.dismiss(); after() }
        fun chips(vararg items: Pair<String, Boolean>, onPick: (Int) -> Unit) = box.addView(LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL; setPadding(0, dp(4f), 0, dp(4f))
            items.forEachIndexed { i, (label, on) ->
                addView(TextView(this@MainActivity).apply {
                    text = label; textSize = 13f; gravity = Gravity.CENTER
                    setTextColor(if (on) Color.WHITE else TEXT)
                    background = rounded(if (on) ACCENT else CARD_HI, 10f)
                    setPadding(dp(10f), 0, dp(10f), 0)
                    setOnClickListener { onPick(i) }
                }, LinearLayout.LayoutParams(0, dp(36f), 1f).apply { if (i > 0) marginStart = dp(6f) })
            }
        })
        fun link(label: String, onClick: () -> Unit) = box.addView(text(label, 14f, ACCENT, bold = true).apply {
            setPadding(0, dp(10f), 0, dp(10f)); setOnClickListener { onClick() }
        })
        head("Touch gestures")
        fun choice(label: String, options: List<Pair<String, String>>, current: String, set: (String) -> Unit) {
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL; setPadding(0, dp(8f), 0, dp(8f))
                addView(text(label, 14f))
                addView(text(Gestures.label(options, current), 13f, ACCENT))
            }
            row.setOnClickListener {
                val ids = options.map { it.first }
                AlertDialog.Builder(this, dialogTheme).setTitle(label)
                    .setSingleChoiceItems(options.map { it.second }.toTypedArray(), ids.indexOf(current).coerceAtLeast(0)) { d, i ->
                        set(ids[i]); (row.getChildAt(1) as TextView).text = options[i].second; d.dismiss()
                    }
                    .setNegativeButton("Cancel", null).show()
            }
            box.addView(row)
        }
        choice("Two-finger drag", Gestures.SCROLL_MODES, store.scrollMode) { store.scrollMode = it }
        slider("Scroll speed", 25, 300, store.scrollSpeed, " %") { store.scrollSpeed = it }
        toggle("Reverse scroll direction", store.scrollReverse) { store.scrollReverse = it }
        choice("Pinch", Gestures.PINCH_MODES, store.pinch) { store.pinch = it }
        for (slot in Gestures.SLOTS) choice(slot.label, Gestures.ACTIONS, store.gesture(slot.key)) { store.setGesture(slot.key, it) }
        link("Reset gestures") { close { store.resetGestures(); settingsDialog() } }
        head("Keyboard and screen")
        choice("Phone keyboard", listOf(
            "normal" to "Normal: suggestions, swipe and voice typing",
            "plain" to "Plain: learns nothing (better for passwords)",
        ), store.phoneKeyboard) { store.phoneKeyboard = it }
        choice("Screen rotation while connected", Gestures.ROTATIONS, store.orientation) { store.orientation = it }
        head("Appearance")
        val themes = listOf("system" to "System", "light" to "Light", "dark" to "Dark", "amoled" to "Black")
        chips(*themes.map { it.second to (store.theme == it.first) }.toTypedArray()) { i ->
            close { store.theme = themes[i].first; recreate() }
        }
        box.addView(text("Accent colour" + if (Supporter.SOLD && !supporter.owned) " (more with Yansi Supporter)" else "", 13f, DIM).apply { setPadding(0, dp(8f), 0, 0) })
        box.addView(LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL; setPadding(0, dp(6f), 0, dp(4f))
            Palette.ACCENTS.forEachIndexed { i, c ->
                val locked = Supporter.SOLD && i > 0 && !supporter.owned
                addView(TextView(this@MainActivity).apply {
                    text = if (locked) "\uD83D\uDD12" else if (ACCENT == c) "✓" else ""
                    gravity = Gravity.CENTER; setTextColor(Color.WHITE); textSize = 13f
                    background = GradientDrawable().apply { shape = GradientDrawable.OVAL; setColor(if (locked) tint(c, 0x80) else c) }
                    contentDescription = Palette.ACCENT_NAMES[i]
                    setOnClickListener { if (locked) close { paywall() } else close { store.accent = i; recreate() } }
                }, LinearLayout.LayoutParams(dp(34f), dp(34f)).apply { marginEnd = dp(10f) })
            }
        })
        if (Supporter.SOLD) {
            head("Yansi Supporter")
            box.addView(text(if (supporter.owned) "Thank you for supporting Yansi." else "Yansi is free. Supporters keep it going and get extra accent colours.", 13f, DIM))
            if (!supporter.owned) link("Become a Supporter") { close { paywall() } }
            link("Restore purchases") { close { supporter.restore(true) } }
        }
        head("Updates")
        toggle("Check for updates when Yansi starts", store.autoUpdate) { store.autoUpdate = it }
        link("Check for updates now") { close { updates.check(true) } }
        head("About")
        link(Rating.LABEL) { close { Rating.open(this) } }
        box.addView(text("This phone: ${deviceName()}\nYansi ${packageManager.getPackageInfo(packageName, 0).versionName}", 13f, DIM))
        dlg = AlertDialog.Builder(this, dialogTheme).setTitle("Settings").setView(ScrollView(this).apply { addView(box) })
            .setPositiveButton("Done") { _, _ -> store.relayUrl = relay.text.toString() }
            .show()
    }

    /** Yansi Supporter paywall (Google Play build only). */
    private fun paywall() {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(dp(24f), dp(8f), dp(24f), dp(8f)) }
        box.addView(text("Yansi is free and open source, with no ads and no account. A one-time Supporter purchase pays for its development.", 14f))
        for (perk in listOf("4 extra accent colours: green, violet, orange and pink", "A Supporter badge on the start screen", "Every Yansi feature stays free for everyone"))
            box.addView(text("•  $perk", 14f, TEXT).apply { setPadding(0, dp(8f), 0, 0) })
        box.addView(text(supporter.price?.let { "One-time purchase: $it. No subscription." } ?: "Loading price from Google Play…", 13f, DIM).apply { setPadding(0, dp(14f), 0, 0) })
        AlertDialog.Builder(this, dialogTheme).setTitle("Yansi Supporter").setView(ScrollView(this).apply { addView(box) })
            .setPositiveButton(supporter.price?.let { "Support for $it" } ?: "Support") { _, _ -> supporter.buy() }
            .setNeutralButton("Restore purchases") { _, _ -> supporter.restore(true) }
            .setNegativeButton("Not now", null)
            .show()
    }
}
