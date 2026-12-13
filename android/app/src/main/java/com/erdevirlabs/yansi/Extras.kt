package com.erdevirlabs.yansi

/**
 * What the start screen offers to the build-specific code (src/github or src/play):
 * AppUpdates, Rating and Supporter exist in both, with the same members.
 */
interface ExtrasHost {
    /** Draw the start screen again (update progress, purchase state changed). */
    fun refresh()
    fun showBanner(msg: String, err: Boolean)
}

/** Colours of the start screen: light, dark or pure black (AMOLED), plus an accent. */
object Palette {
    val ACCENTS = intArrayOf(
        0xFF4C8DFF.toInt(), // blue (free)
        0xFF2FBF71.toInt(), // green
        0xFF9B6BFF.toInt(), // violet
        0xFFFF8A3D.toInt(), // orange
        0xFFFF5FA2.toInt(), // pink
    )
    val ACCENT_NAMES = arrayOf("Blue", "Green", "Violet", "Orange", "Pink")

    var light = false
        private set

    fun apply(ctx: android.content.Context, store: Store) {
        val night = (ctx.resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
            android.content.res.Configuration.UI_MODE_NIGHT_YES
        val mode = when (store.theme) { "light", "dark", "amoled" -> store.theme; else -> if (night) "dark" else "light" }
        light = mode == "light"
        with(MainActivity) {
            when (mode) {
                "light" -> { BG = 0xFFF4F5F8.toInt(); CARD = 0xFFFFFFFF.toInt(); CARD_HI = 0xFFEBEDF2.toInt(); LINE = 0xFFDCE0E7.toInt()
                    TEXT = 0xFF15181E.toInt(); DIM = 0xFF5E6675.toInt(); OK = 0xFF15965A.toInt(); WARN = 0xFFB86E00.toInt(); BAD = 0xFFD23B3B.toInt() }
                "amoled" -> { BG = 0xFF000000.toInt(); CARD = 0xFF0B0C0F.toInt(); CARD_HI = 0xFF17191E.toInt(); LINE = 0xFF22252C.toInt()
                    TEXT = 0xFFF1F3F7.toInt(); DIM = 0xFF98A0AE.toInt(); OK = 0xFF3DD68C.toInt(); WARN = 0xFFFFB547.toInt(); BAD = 0xFFFF6464.toInt() }
                else -> { BG = 0xFF0F1115.toInt(); CARD = 0xFF1A1D24.toInt(); CARD_HI = 0xFF232731.toInt(); LINE = 0xFF2C313C.toInt()
                    TEXT = 0xFFF1F3F7.toInt(); DIM = 0xFF98A0AE.toInt(); OK = 0xFF3DD68C.toInt(); WARN = 0xFFFFB547.toInt(); BAD = 0xFFFF6464.toInt() }
            }
            val i = store.accent.coerceIn(0, ACCENTS.size - 1)
            ACCENT = ACCENTS[if (i == 0 || store.supporter || !Supporter.SOLD) i else 0]
        }
    }
}
