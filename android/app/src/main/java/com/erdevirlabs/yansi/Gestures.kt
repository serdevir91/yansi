package com.erdevirlabs.yansi

/**
 * Touch gestures and what they do on the computer; chosen in Settings > Touch gestures.
 * Shortcuts use Mac keys (a Windows host maps ⌘ to Ctrl and Ctrl to Win).
 */
object Gestures {
    /** Action id -> label. */
    val ACTIONS = listOf(
        "off" to "Do nothing",
        "left_click" to "Click",
        "double_click" to "Double click",
        "right_click" to "Right click",
        "middle_click" to "Middle click",
        "host_kb" to "Computer's on-screen keyboard",
        "phone_kb" to "Phone keyboard",
        "toolbar" to "Show the toolbar",
        "mission" to "Mission Control (Ctrl ↑)",
        "app_windows" to "App windows (Ctrl ↓)",
        "desk_left" to "Desktop on the left (Ctrl ←)",
        "desk_right" to "Desktop on the right (Ctrl →)",
        "show_desktop" to "Show desktop (F11)",
        "app_switch" to "Switch app (⌘ Tab)",
        "back" to "Back (⌘ [)",
        "forward" to "Forward (⌘ ])",
        "copy" to "Copy (⌘ C)",
        "paste" to "Paste (⌘ V)",
        "undo" to "Undo (⌘ Z)",
        "esc" to "Esc",
        "enter" to "Return",
    )

    data class Slot(val key: String, val label: String, val default: String)

    val SLOTS = listOf(
        Slot("two_tap", "Two-finger tap", "right_click"),
        Slot("three_tap", "Three-finger tap", "phone_kb"),
        Slot("three_up", "Three-finger swipe up", "mission"),
        Slot("three_down", "Three-finger swipe down", "app_windows"),
        Slot("three_left", "Three-finger swipe left", "desk_right"),
        Slot("three_right", "Three-finger swipe right", "desk_left"),
        Slot("long_press", "Touch and hold", "right_click"),
    )

    /** Two-finger drag. */
    val SCROLL_MODES = listOf(
        "wheel" to "Scroll like a mouse wheel",
        "smooth" to "Scroll smoothly (touchpad)",
        "off" to "Do nothing",
    )

    /** Two-finger pinch. */
    val PINCH_MODES = listOf(
        "view" to "Zoom the picture on the phone",
        "host" to "Zoom on the computer (⌘ + / ⌘ −)",
        "off" to "Do nothing",
    )

    /** Stream screen rotation (Store.orientation). */
    val ROTATIONS = listOf(
        "landscape" to "Landscape",
        "portrait" to "Portrait",
        "auto" to "Auto rotate (follows the phone)",
    )

    fun default(key: String) = SLOTS.firstOrNull { it.key == key }?.default ?: "off"

    fun label(options: List<Pair<String, String>>, id: String) = options.firstOrNull { it.first == id }?.second ?: options.first().second
}
