package com.erdevirlabs.yansi

import android.app.Activity
import android.content.Intent
import android.net.Uri
import com.google.android.play.core.review.ReviewManagerFactory

/** Google Play build: in-app review (Play decides whether the dialog shows) + store page fallback. */
object Rating {
    const val LABEL = "Rate Yansi"

    fun ask(act: Activity) {
        val m = ReviewManagerFactory.create(act)
        m.requestReviewFlow().addOnCompleteListener { t ->
            if (t.isSuccessful && !act.isFinishing) m.launchReviewFlow(act, t.result)
        }
    }

    /** Settings button: the review dialog may be rate-limited, so open the store page. */
    fun open(act: Activity) {
        val id = act.packageName
        try {
            act.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=$id")).setPackage("com.android.vending"))
        } catch (_: Exception) {
            act.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://play.google.com/store/apps/details?id=$id")))
        }
    }
}
