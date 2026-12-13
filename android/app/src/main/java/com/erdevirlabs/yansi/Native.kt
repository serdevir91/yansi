package com.erdevirlabs.yansi

import java.nio.ByteBuffer

/** Rust core (libyansi.so): pairing, connection, FEC, crypto. */
object Native {
    init { System.loadLibrary("yansi") }

    external fun lastError(): String
    external fun discover(waitMs: Int): String
    external fun pair(host: String, code: String, deviceName: String, relay: String): String
    external fun connect(addr: String, remoteId: String, relay: String, keyHex: String, deviceIdHex: String, kbps: Int, remoteKbps: Int, fps: Int, fec: Int): Long
    external fun width(h: Long): Int
    external fun height(h: Long): Int
    external fun nextFrame(h: Long, buf: ByteBuffer, timeoutMs: Int): Int
    external fun frameFlags(h: Long): Int
    external fun mouseMove(h: Long, x: Float, y: Float)
    external fun mouseButton(h: Long, button: Int, down: Boolean)
    external fun scroll(h: Long, dx: Float, dy: Float, pixels: Boolean)
    external fun key(h: Long, code: Int, down: Boolean)
    external fun text(h: Long, text: String)
    external fun clipboard(h: Long, text: String)
    external fun pollClipboard(h: Long): String?
    external fun requestKeyframe(h: Long)
    external fun setBitrate(h: Long, kbps: Int)
    external fun releaseAll(h: Long)
    external fun stats(h: Long): String
    external fun close(h: Long)

    const val BTN_LEFT = 0
    const val BTN_RIGHT = 1
    const val BTN_MIDDLE = 2
    const val BTN_BACK = 3
    const val BTN_FORWARD = 4
}
