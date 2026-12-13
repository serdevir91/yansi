package com.erdevirlabs.yansi

import android.app.Activity
import android.content.Intent
import com.google.android.play.core.appupdate.AppUpdateInfo
import com.google.android.play.core.appupdate.AppUpdateManagerFactory
import com.google.android.play.core.appupdate.AppUpdateOptions
import com.google.android.play.core.install.InstallStateUpdatedListener
import com.google.android.play.core.install.model.AppUpdateType
import com.google.android.play.core.install.model.InstallStatus
import com.google.android.play.core.install.model.UpdateAvailability

/** Google Play build: Play in-app updates (flexible: download in the background, then restart). */
class AppUpdates(private val act: Activity, private val host: ExtrasHost) {
    private val mgr = AppUpdateManagerFactory.create(act)
    private var info: AppUpdateInfo? = null
    private var downloaded = false

    val available: String? get() = when {
        downloaded -> "Downloaded. Restart Yansi to finish."
        info != null -> "A new version is on Google Play."
        else -> null
    }
    var status: String? = null
        private set
    val actionLabel: String get() = if (downloaded) "Restart" else "Update"

    private val listener = InstallStateUpdatedListener { st ->
        when (st.installStatus()) {
            InstallStatus.DOWNLOADING -> {
                val total = st.totalBytesToDownload()
                status = if (total > 0) "Downloading… ${st.bytesDownloaded() * 100 / total} %" else "Downloading…"
                host.refresh()
            }
            InstallStatus.DOWNLOADED -> { status = null; downloaded = true; host.refresh() }
            InstallStatus.FAILED -> { status = null; host.showBanner("Update failed. Try again from Google Play.", true) }
            InstallStatus.CANCELED -> { status = null; host.refresh() }
            else -> {}
        }
    }

    init { mgr.registerListener(listener) }

    fun check(manual: Boolean) {
        mgr.appUpdateInfo.addOnSuccessListener { i ->
            when {
                i.installStatus() == InstallStatus.DOWNLOADED -> { downloaded = true; host.refresh() }
                i.updateAvailability() == UpdateAvailability.UPDATE_AVAILABLE && i.isUpdateTypeAllowed(AppUpdateType.FLEXIBLE) -> {
                    info = i; host.refresh()
                }
                manual -> host.showBanner("Yansi is up to date.", false)
            }
        }.addOnFailureListener {
            if (manual) host.showBanner("Could not check for updates (Google Play not reachable).", true)
        }
    }

    fun start() {
        if (downloaded) { mgr.completeUpdate(); return }
        val i = info ?: return
        try {
            mgr.startUpdateFlowForResult(i, act, AppUpdateOptions.newBuilder(AppUpdateType.FLEXIBLE).build(), 4711)
            info = null
            status = "Waiting for Google Play…"
            host.refresh()
        } catch (e: Exception) {
            host.showBanner("Could not start the update: ${e.message}", true)
        }
    }

    fun onResume() {
        mgr.appUpdateInfo.addOnSuccessListener { i ->
            if (i.installStatus() == InstallStatus.DOWNLOADED && !downloaded) { downloaded = true; status = null; host.refresh() }
        }
    }

    fun onIntent(i: Intent?) {}

    fun close() { mgr.unregisterListener(listener) }
}
