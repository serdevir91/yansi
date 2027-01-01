package com.erdevirlabs.yansi

/** The Google Play build shares the screen view-only: no accessibility service. */
object Control {
    const val SUPPORTED = false
    fun enabled() = false
    fun openSettings(@Suppress("UNUSED_PARAMETER") a: android.app.Activity) {}
}
