package com.erdevirlabs.yansi

import android.app.Activity

/** GitHub build: nothing is sold; every accent colour is free. */
class Supporter(act: Activity, host: ExtrasHost, private val store: Store) {
    companion object { const val SOLD = false }
    val owned: Boolean get() = true
    val price: String? get() = null
    fun buy() {}
    fun restore(manual: Boolean) {}
    fun close() {}
}
