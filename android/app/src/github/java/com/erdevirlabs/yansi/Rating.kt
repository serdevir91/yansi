package com.erdevirlabs.yansi

import android.app.Activity
import android.content.Intent
import android.net.Uri

/** GitHub build: no store to rate in, so "rate" means a star or an issue on GitHub. */
object Rating {
    const val LABEL = "Star Yansi on GitHub"
    /** Milestone prompt: nothing on GitHub builds. */
    fun ask(act: Activity) {}
    fun open(act: Activity) {
        act.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/serdevir91/yansi")))
    }
}
