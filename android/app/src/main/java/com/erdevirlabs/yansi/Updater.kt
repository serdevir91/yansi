package com.erdevirlabs.yansi

import android.app.Activity
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/**
 * Update from the latest GitHub release: download the APK, then install it with
 * PackageInstaller (Android shows its own "Update this app?" confirmation).
 * No data about the user is sent; GitHub only sees a plain HTTPS request.
 */
object Updater {
    const val ACTION_STATUS = "com.erdevirlabs.yansi.INSTALL_STATUS"
    private const val API = "https://api.github.com/repos/serdevir91/yansi/releases/latest"

    data class Release(val version: String, val page: String, val apkUrl: String?)

    /** Blocking: call from a background thread. */
    fun latest(): Release {
        val c = URL(API).openConnection() as HttpURLConnection
        c.connectTimeout = 8000; c.readTimeout = 8000
        c.setRequestProperty("Accept", "application/vnd.github+json")
        c.setRequestProperty("User-Agent", "yansi-android")
        try {
            val j = JSONObject(c.inputStream.bufferedReader().readText())
            val assets = j.optJSONArray("assets")
            var apk: String? = null
            if (assets != null) for (i in 0 until assets.length()) {
                val a = assets.getJSONObject(i)
                if (a.optString("name").endsWith("-android.apk")) apk = a.optString("browser_download_url")
            }
            return Release(j.getString("tag_name").removePrefix("v"), j.optString("html_url"), apk)
        } finally {
            c.disconnect()
        }
    }

    fun newer(a: String, b: String): Boolean {
        val x = a.substringBefore('-').split('.').map { it.toIntOrNull() ?: 0 }
        val y = b.substringBefore('-').split('.').map { it.toIntOrNull() ?: 0 }
        for (i in 0 until maxOf(x.size, y.size)) {
            val d = x.getOrElse(i) { 0 } - y.getOrElse(i) { 0 }
            if (d != 0) return d > 0
        }
        return false
    }

    /** Blocking download into the app cache. [progress] gets 0..100 (or -1 if the size is unknown). */
    fun download(act: Activity, r: Release, progress: (Int) -> Unit): File {
        val dir = File(act.cacheDir, "update").apply { mkdirs(); listFiles()?.forEach { it.delete() } }
        val out = File(dir, "yansi-${r.version}.apk")
        val c = URL(r.apkUrl).openConnection() as HttpURLConnection
        c.connectTimeout = 10000; c.readTimeout = 20000
        c.setRequestProperty("User-Agent", "yansi-android")
        try {
            if (c.responseCode !in 200..299) throw IllegalStateException("download failed (HTTP ${c.responseCode})")
            val total = c.contentLengthLong
            var done = 0L; var last = -2
            c.inputStream.use { inp ->
                out.outputStream().use { o ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = inp.read(buf)
                        if (n < 0) break
                        o.write(buf, 0, n); done += n
                        val p = if (total > 0) (done * 100 / total).toInt() else -1
                        if (p != last) { last = p; progress(p) }
                    }
                }
            }
            if (total > 0 && done != total) throw IllegalStateException("download incomplete")
        } finally {
            c.disconnect()
        }
        return out
    }

    /** Hands the APK to the system installer. The result comes back to MainActivity as [ACTION_STATUS]. */
    fun install(act: Activity, apk: File) {
        val pi = act.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(act.packageName)
            if (Build.VERSION.SDK_INT >= 31) setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        val id = pi.createSession(params)
        pi.openSession(id).use { s ->
            s.openWrite("yansi.apk", 0, apk.length()).use { o ->
                apk.inputStream().use { it.copyTo(o) }
                s.fsync(o)
            }
            val intent = Intent(act, MainActivity::class.java).setAction(ACTION_STATUS)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
            s.commit(PendingIntent.getActivity(act, 0, intent, flags).intentSender)
        }
    }
}
