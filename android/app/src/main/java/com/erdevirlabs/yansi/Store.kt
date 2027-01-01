package com.erdevirlabs.yansi

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

data class SavedHost(val name: String, var addr: String, val deviceId: String, val key: String, var lastUsed: Long = 0, var remoteId: String = "")

/** Saved Macs and settings in private SharedPreferences (backups are off in the manifest). */
class Store(ctx: Context) {
    private val p = ctx.getSharedPreferences("yansi", Context.MODE_PRIVATE)

    var bitrateMbps: Int
        get() = p.getInt("bitrate", 20)
        set(v) = p.edit().putInt("bitrate", v).apply()
    var fps: Int
        get() = p.getInt("fps", 60)
        set(v) = p.edit().putInt("fps", v).apply()
    var fec: Int
        get() = p.getInt("fec", 15)
        set(v) = p.edit().putInt("fec", v).apply()
    /** true = trackpad (relative cursor), false = touchscreen (tap where you want). */
    var trackpad: Boolean
        get() = p.getBoolean("trackpad", false)
        set(v) = p.edit().putBoolean("trackpad", v).apply()
    /** Bitrate cap over the internet (lowered automatically when the link is weak). */
    var remoteMbps: Int
        get() = p.getInt("remoteMbps", 12)
        set(v) = p.edit().putInt("remoteMbps", v).apply()
    /** Own iroh relay URL, empty = public relays. */
    var relayUrl: String
        get() = p.getString("relayUrl", "") ?: ""
        set(v) = p.edit().putString("relayUrl", v.trim()).apply()
    var shareClipboard: Boolean
        get() = p.getBoolean("clipboard", true)
        set(v) = p.edit().putBoolean("clipboard", v).apply()
    var autoUpdate: Boolean
        get() = p.getBoolean("auto_update", true)
        set(v) = p.edit().putBoolean("auto_update", v).apply()

    /** Phone keyboard: "normal" (suggestions, swipe, voice typing) or "plain" (nothing learned, like a password field). */
    var phoneKeyboard: String
        get() = p.getString("phone_kb", "normal") ?: "normal"
        set(v) = p.edit().putString("phone_kb", v).apply()
    /** Stream screen rotation: "landscape", "portrait" or "auto" (follows the phone, honours rotation lock). */
    var orientation: String
        get() = p.getString("orientation", "landscape") ?: "landscape"
        set(v) = p.edit().putString("orientation", v).apply()
    /** Action id for a touch gesture slot (see [Gestures.SLOTS]). */
    fun gesture(key: String): String = p.getString("g_$key", Gestures.default(key)) ?: Gestures.default(key)
    fun setGesture(key: String, action: String) = p.edit().putString("g_$key", action).apply()
    /** Two-finger drag: "wheel", "smooth" or "off". */
    var scrollMode: String
        get() = p.getString("scroll_mode", "wheel") ?: "wheel"
        set(v) = p.edit().putString("scroll_mode", v).apply()
    /** Scroll speed in percent (25..300). */
    var scrollSpeed: Int
        get() = p.getInt("scroll_speed", 100)
        set(v) = p.edit().putInt("scroll_speed", v).apply()
    var scrollReverse: Boolean
        get() = p.getBoolean("scroll_reverse", false)
        set(v) = p.edit().putBoolean("scroll_reverse", v).apply()
    /** Pinch: "view" (zoom the picture), "host" (⌘+/⌘− on the computer) or "off". */
    var pinch: String
        get() = p.getString("pinch", "view") ?: "view"
        set(v) = p.edit().putString("pinch", v).apply()
    fun resetGestures() {
        val e = p.edit()
        for (s in Gestures.SLOTS) e.remove("g_${s.key}")
        e.remove("scroll_mode").remove("scroll_speed").remove("scroll_reverse").remove("pinch").apply()
    }

    /** "system", "light", "dark" or "amoled". */
    var theme: String
        get() = p.getString("theme", "system") ?: "system"
        set(v) = p.edit().putString("theme", v).apply()
    /** Index into [Palette.ACCENTS]; 0 is free, the others come with Yansi Supporter. */
    var accent: Int
        get() = p.getInt("accent", 0)
        set(v) = p.edit().putInt("accent", v).apply()
    /** Cached Supporter entitlement, so it also works offline. */
    var supporter: Boolean
        get() = p.getBoolean("supporter", false)
        set(v) = p.edit().putBoolean("supporter", v).apply()
    /** Successful connections, for the one-time review prompt. */
    var sessions: Int
        get() = p.getInt("sessions", 0)
        set(v) = p.edit().putInt("sessions", v).apply()
    var reviewAsked: Boolean
        get() = p.getBoolean("review_asked", false)
        set(v) = p.edit().putBoolean("review_asked", v).apply()

    fun hosts(): MutableList<SavedHost> {
        val arr = JSONArray(p.getString("hosts", "[]"))
        return MutableList(arr.length()) { i ->
            val o = arr.getJSONObject(i)
            SavedHost(o.getString("name"), o.getString("addr"), o.getString("deviceId"), o.getString("key"), o.optLong("lastUsed"), o.optString("remoteId", ""))
        }
    }

    fun saveHosts(list: List<SavedHost>) {
        val arr = JSONArray()
        for (h in list) arr.put(JSONObject().put("name", h.name).put("addr", h.addr).put("deviceId", h.deviceId).put("key", h.key).put("lastUsed", h.lastUsed).put("remoteId", h.remoteId))
        p.edit().putString("hosts", arr.toString()).apply()
    }

    /**
     * Save a paired device in place of its old entry. Same remote id or address = the same device.
     * So is the same name, unless the remote ids say these are two (two phones of one model):
     * then the new one gets a number. Returns it as saved. Keep in step with client/src/config.rs `put`.
     */
    fun upsert(h: SavedHost): SavedHost {
        val l = hosts().filterNot {
            (h.remoteId.isNotEmpty() && it.remoteId == h.remoteId) || (h.addr.isNotEmpty() && it.addr == h.addr) ||
                (it.name == h.name && (h.remoteId.isEmpty() || it.remoteId.isEmpty()))
        }.toMutableList()
        var name = h.name
        var n = 2
        while (l.any { it.name == name }) name = "${h.name} ${n++}"
        val saved = h.copy(name = name)
        l.add(saved)
        saveHosts(l)
        return saved
    }
}

/** A remote id is 64 hex characters (the Mac shows it under Remote access). */
fun isRemoteId(s: String) = s.trim().length == 64 && s.trim().all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }
