package com.erdevirlabs.yansi

import android.app.Activity
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import java.io.File

/** GitHub build: checks GitHub Releases and installs the new APK itself (PackageInstaller). */
class AppUpdates(private val act: Activity, private val host: ExtrasHost) {
    private val ui = Handler(Looper.getMainLooper())
    private var release: Updater.Release? = null
    private var pendingApk: File? = null // waiting for "install unknown apps"

    /** Text for the update card, null = no update. */
    val available: String? get() = release?.let { "Yansi ${it.version}" }
    /** Progress text while downloading or installing. */
    var status: String? = null
        private set
    val actionLabel: String get() = if (release?.apkUrl != null) "Update" else "Download"

    /** Asks GitHub for the latest release (no data about the user is sent). */
    fun check(manual: Boolean) {
        Thread {
            try {
                val r = Updater.latest()
                val cur = act.packageManager.getPackageInfo(act.packageName, 0).versionName ?: "0"
                ui.post {
                    if (Updater.newer(r.version, cur)) { release = r; host.refresh() }
                    else if (manual) host.showBanner("Yansi is up to date ($cur).", false)
                }
            } catch (_: Exception) {
                if (manual) ui.post { host.showBanner("Could not check for updates.", true) }
            }
        }.start()
    }

    fun start() {
        val r = release ?: return
        if (r.apkUrl == null) { act.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(r.page))); return }
        if (status != null) return
        status = "Downloading…"; host.refresh()
        Thread {
            try {
                val apk = Updater.download(act, r) { p ->
                    ui.post { status = if (p >= 0) "Downloading… $p %" else "Downloading…"; host.refresh() }
                }
                ui.post { status = "Installing…"; host.refresh(); install(apk) }
            } catch (e: Exception) {
                ui.post { status = null; host.showBanner("Update failed: ${e.message ?: "download error"}", true) }
            }
        }.start()
    }

    private fun install(apk: File) {
        if (Build.VERSION.SDK_INT >= 26 && !act.packageManager.canRequestPackageInstalls()) {
            // Android asks once per app: allow Yansi to install updates, then come back.
            pendingApk = apk
            status = null
            host.showBanner("Allow \"Install unknown apps\" for Yansi, then go back to finish the update.", false)
            act.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${act.packageName}")))
            return
        }
        try {
            Updater.install(act, apk)
        } catch (e: Exception) {
            status = null; host.showBanner("Update failed: ${e.message}", true)
        }
    }

    fun onResume() {
        pendingApk?.let { apk ->
            if (Build.VERSION.SDK_INT < 26 || act.packageManager.canRequestPackageInstalls()) { pendingApk = null; install(apk) }
        }
    }

    /** Result of PackageInstaller, delivered to MainActivity as an intent. */
    fun onIntent(i: Intent?) {
        if (i?.action != Updater.ACTION_STATUS) return
        when (i.getIntExtra(PackageInstaller.EXTRA_STATUS, -999)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val confirm = if (Build.VERSION.SDK_INT >= 33) i.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
                    else i.getParcelableExtra(Intent.EXTRA_INTENT)
                confirm?.let { act.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }
            PackageInstaller.STATUS_SUCCESS -> { status = null; host.refresh() }
            else -> {
                status = null
                host.showBanner("Update not installed: ${i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "cancelled"}", true)
            }
        }
        act.intent = Intent(act, MainActivity::class.java)
    }

    fun close() {}
}
