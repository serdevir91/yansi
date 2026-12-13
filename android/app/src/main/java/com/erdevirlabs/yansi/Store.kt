package com.erdevirlabs.yansi

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

data class SavedHost(val name: String, var addr: String, val deviceId: String, val key: String, var lastUsed: Long = 0)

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
    var shareClipboard: Boolean
        get() = p.getBoolean("clipboard", true)
        set(v) = p.edit().putBoolean("clipboard", v).apply()

    fun hosts(): MutableList<SavedHost> {
        val arr = JSONArray(p.getString("hosts", "[]"))
        return MutableList(arr.length()) { i ->
            val o = arr.getJSONObject(i)
            SavedHost(o.getString("name"), o.getString("addr"), o.getString("deviceId"), o.getString("key"), o.optLong("lastUsed"))
        }
    }

    fun saveHosts(list: List<SavedHost>) {
        val arr = JSONArray()
        for (h in list) arr.put(JSONObject().put("name", h.name).put("addr", h.addr).put("deviceId", h.deviceId).put("key", h.key).put("lastUsed", h.lastUsed))
        p.edit().putString("hosts", arr.toString()).apply()
    }

    fun upsert(h: SavedHost) {
        val l = hosts().filter { it.name != h.name && it.addr != h.addr }.toMutableList()
        l.add(h)
        saveHosts(l)
    }
}
