package com.erdevirlabs.yansi

import android.view.KeyEvent

/** Android key codes -> macOS virtual key codes (kVK_*). */
object Keys {
    const val CMD = 0x37
    const val SHIFT = 0x38
    const val OPTION = 0x3A
    const val CONTROL = 0x3B
    const val RETURN = 0x24
    const val TAB = 0x30
    const val DELETE = 0x33
    const val ESCAPE = 0x35
    const val FWD_DELETE = 0x75
    const val LEFT = 0x7B
    const val RIGHT = 0x7C
    const val DOWN = 0x7D
    const val UP = 0x7E
    /** Pseudo key (proto `KEY_TOGGLE_OSK`): shows/hides the computer's on-screen keyboard. */
    const val TOGGLE_OSK = 0xF001
    /** Pseudo keys for a phone's system buttons (proto `KEY_PHONE_*`). */
    const val PHONE_BACK = 0xF002
    const val PHONE_HOME = 0xF003
    const val PHONE_RECENTS = 0xF004

    private val map = mapOf(
        KeyEvent.KEYCODE_A to 0x00, KeyEvent.KEYCODE_S to 0x01, KeyEvent.KEYCODE_D to 0x02, KeyEvent.KEYCODE_F to 0x03,
        KeyEvent.KEYCODE_H to 0x04, KeyEvent.KEYCODE_G to 0x05, KeyEvent.KEYCODE_Z to 0x06, KeyEvent.KEYCODE_X to 0x07,
        KeyEvent.KEYCODE_C to 0x08, KeyEvent.KEYCODE_V to 0x09, KeyEvent.KEYCODE_B to 0x0B, KeyEvent.KEYCODE_Q to 0x0C,
        KeyEvent.KEYCODE_W to 0x0D, KeyEvent.KEYCODE_E to 0x0E, KeyEvent.KEYCODE_R to 0x0F, KeyEvent.KEYCODE_Y to 0x10,
        KeyEvent.KEYCODE_T to 0x11, KeyEvent.KEYCODE_1 to 0x12, KeyEvent.KEYCODE_2 to 0x13, KeyEvent.KEYCODE_3 to 0x14,
        KeyEvent.KEYCODE_4 to 0x15, KeyEvent.KEYCODE_6 to 0x16, KeyEvent.KEYCODE_5 to 0x17, KeyEvent.KEYCODE_EQUALS to 0x18,
        KeyEvent.KEYCODE_9 to 0x19, KeyEvent.KEYCODE_7 to 0x1A, KeyEvent.KEYCODE_MINUS to 0x1B, KeyEvent.KEYCODE_8 to 0x1C,
        KeyEvent.KEYCODE_0 to 0x1D, KeyEvent.KEYCODE_RIGHT_BRACKET to 0x1E, KeyEvent.KEYCODE_O to 0x1F, KeyEvent.KEYCODE_U to 0x20,
        KeyEvent.KEYCODE_LEFT_BRACKET to 0x21, KeyEvent.KEYCODE_I to 0x22, KeyEvent.KEYCODE_P to 0x23, KeyEvent.KEYCODE_ENTER to RETURN,
        KeyEvent.KEYCODE_L to 0x25, KeyEvent.KEYCODE_J to 0x26, KeyEvent.KEYCODE_APOSTROPHE to 0x27, KeyEvent.KEYCODE_K to 0x28,
        KeyEvent.KEYCODE_SEMICOLON to 0x29, KeyEvent.KEYCODE_BACKSLASH to 0x2A, KeyEvent.KEYCODE_COMMA to 0x2B, KeyEvent.KEYCODE_SLASH to 0x2C,
        KeyEvent.KEYCODE_N to 0x2D, KeyEvent.KEYCODE_M to 0x2E, KeyEvent.KEYCODE_PERIOD to 0x2F, KeyEvent.KEYCODE_TAB to TAB,
        KeyEvent.KEYCODE_SPACE to 0x31, KeyEvent.KEYCODE_GRAVE to 0x32, KeyEvent.KEYCODE_DEL to DELETE, KeyEvent.KEYCODE_ESCAPE to ESCAPE,
        KeyEvent.KEYCODE_META_RIGHT to 0x36, KeyEvent.KEYCODE_META_LEFT to CMD, KeyEvent.KEYCODE_SHIFT_LEFT to SHIFT,
        KeyEvent.KEYCODE_CAPS_LOCK to 0x39, KeyEvent.KEYCODE_ALT_LEFT to OPTION, KeyEvent.KEYCODE_CTRL_LEFT to CONTROL,
        KeyEvent.KEYCODE_SHIFT_RIGHT to 0x3C, KeyEvent.KEYCODE_ALT_RIGHT to 0x3D, KeyEvent.KEYCODE_CTRL_RIGHT to 0x3E,
        KeyEvent.KEYCODE_FUNCTION to 0x3F, KeyEvent.KEYCODE_F5 to 0x60, KeyEvent.KEYCODE_F6 to 0x61, KeyEvent.KEYCODE_F7 to 0x62,
        KeyEvent.KEYCODE_F3 to 0x63, KeyEvent.KEYCODE_F8 to 0x64, KeyEvent.KEYCODE_F9 to 0x65, KeyEvent.KEYCODE_F11 to 0x67,
        KeyEvent.KEYCODE_F10 to 0x6D, KeyEvent.KEYCODE_F12 to 0x6F, KeyEvent.KEYCODE_MOVE_HOME to 0x73, KeyEvent.KEYCODE_PAGE_UP to 0x74,
        KeyEvent.KEYCODE_FORWARD_DEL to FWD_DELETE, KeyEvent.KEYCODE_F4 to 0x76, KeyEvent.KEYCODE_MOVE_END to 0x77, KeyEvent.KEYCODE_F2 to 0x78,
        KeyEvent.KEYCODE_PAGE_DOWN to 0x79, KeyEvent.KEYCODE_F1 to 0x7A, KeyEvent.KEYCODE_DPAD_LEFT to LEFT,
        KeyEvent.KEYCODE_DPAD_RIGHT to RIGHT, KeyEvent.KEYCODE_DPAD_DOWN to DOWN, KeyEvent.KEYCODE_DPAD_UP to UP,
        KeyEvent.KEYCODE_NUMPAD_0 to 0x52, KeyEvent.KEYCODE_NUMPAD_1 to 0x53, KeyEvent.KEYCODE_NUMPAD_2 to 0x54,
        KeyEvent.KEYCODE_NUMPAD_3 to 0x55, KeyEvent.KEYCODE_NUMPAD_4 to 0x56, KeyEvent.KEYCODE_NUMPAD_5 to 0x57,
        KeyEvent.KEYCODE_NUMPAD_6 to 0x58, KeyEvent.KEYCODE_NUMPAD_7 to 0x59, KeyEvent.KEYCODE_NUMPAD_8 to 0x5B,
        KeyEvent.KEYCODE_NUMPAD_9 to 0x5C, KeyEvent.KEYCODE_NUMPAD_DOT to 0x41, KeyEvent.KEYCODE_NUMPAD_MULTIPLY to 0x43,
        KeyEvent.KEYCODE_NUMPAD_ADD to 0x45, KeyEvent.KEYCODE_NUMPAD_DIVIDE to 0x4B, KeyEvent.KEYCODE_NUMPAD_ENTER to 0x4C,
        KeyEvent.KEYCODE_NUMPAD_SUBTRACT to 0x4E, KeyEvent.KEYCODE_NUMPAD_EQUALS to 0x51,
    )

    fun mac(androidCode: Int): Int? = map[androidCode]

    /** US-position key for a character, used for shortcuts (Cmd+C) typed on the phone keyboard. */
    fun forChar(c: Char): Int? {
        val lc = c.lowercaseChar()
        val code = when (lc) {
            in 'a'..'z' -> KeyEvent.KEYCODE_A + (lc - 'a')
            in '0'..'9' -> KeyEvent.KEYCODE_0 + (lc - '0')
            ' ' -> KeyEvent.KEYCODE_SPACE
            ',' -> KeyEvent.KEYCODE_COMMA
            '.' -> KeyEvent.KEYCODE_PERIOD
            '/' -> KeyEvent.KEYCODE_SLASH
            '-' -> KeyEvent.KEYCODE_MINUS
            '=' -> KeyEvent.KEYCODE_EQUALS
            ';' -> KeyEvent.KEYCODE_SEMICOLON
            '[' -> KeyEvent.KEYCODE_LEFT_BRACKET
            ']' -> KeyEvent.KEYCODE_RIGHT_BRACKET
            else -> return null
        }
        return map[code]
    }
}
