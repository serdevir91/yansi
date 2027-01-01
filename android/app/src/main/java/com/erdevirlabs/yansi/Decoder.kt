package com.erdevirlabs.yansi

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.util.Log
import android.view.Surface
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Pulls Annex-B H.264 frames from the Rust core and decodes them with the hardware
 * decoder straight onto the Surface. Every frame is shown as soon as it is decoded.
 */
class Decoder(private val handle: Long, private val surface: Surface, private val onSize: (Int, Int) -> Unit, private val onClosed: () -> Unit) : Thread("yansi-decode") {
    @Volatile var running = true
    @Volatile var framesShown = 0L
    @Volatile var decodeUsSum = 0L
    @Volatile private var codec: MediaCodec? = null
    private var sps: ByteArray? = null
    private var buf: ByteBuffer = ByteBuffer.allocateDirect(2 shl 20).order(ByteOrder.nativeOrder())
    private var pts = 0L
    private val queuedAt = java.util.concurrent.ConcurrentHashMap<Long, Long>()
    private var output: Thread? = null

    override fun run() {
        android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_DISPLAY)
        while (running) {
            val n = Native.nextFrame(handle, buf, 50)
            when {
                n == -1 -> { running = false; onClosed(); break }
                n == -2 -> continue
                n < -16 -> { buf = ByteBuffer.allocateDirect(-(n + 16) + 65536).order(ByteOrder.nativeOrder()); continue }
            }
            val key = Native.frameFlags(handle) and 1 != 0
            val data = ByteArray(n)
            buf.position(0)
            buf.get(data, 0, n)
            try {
                // A phone that turned sends a picture of another shape: start a fresh decoder for it.
                if (key && codec != null && !spsOf(data).contentEquals(sps)) release()
                if (codec == null) {
                    if (!key) { Native.requestKeyframe(handle); continue }
                    codec = create(data) ?: continue
                    sps = spsOf(data)
                    startOutput(codec!!)
                }
                feed(data, key)
            } catch (e: Exception) {
                Log.w("yansi", "decoder error, restarting", e)
                release()
                Native.requestKeyframe(handle)
            }
        }
        release()
    }

    private fun spsOf(d: ByteArray) = splitNals(d).firstOrNull { it.size > 4 && (it[4].toInt() and 0x1F) == 7 }

    private fun create(keyframe: ByteArray): MediaCodec? {
        val nals = splitNals(keyframe)
        val sps = nals.firstOrNull { it.size > 4 && (it[4].toInt() and 0x1F) == 7 } ?: return null
        val pps = nals.firstOrNull { it.size > 4 && (it[4].toInt() and 0x1F) == 8 } ?: return null
        val w = Native.width(handle).coerceAtLeast(16)
        val h = Native.height(handle).coerceAtLeast(16)
        val fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h)
        fmt.setByteBuffer("csd-0", ByteBuffer.wrap(sps))
        fmt.setByteBuffer("csd-1", ByteBuffer.wrap(pps))
        fmt.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 4 shl 20)
        if (Build.VERSION.SDK_INT >= 30) fmt.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        fmt.setInteger(MediaFormat.KEY_PRIORITY, 0)
        fmt.setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
        // Vendor low-latency switches; unknown keys are ignored.
        fmt.setInteger("vendor.qti-ext-dec-low-latency.enable", 1)
        fmt.setInteger("vendor.rtc-ext-dec-low-latency.enable", 1)
        val c = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        try {
            c.configure(fmt, surface, null, 0)
        } catch (e: Exception) {
            // Some decoders refuse the vendor keys: retry with the plain format.
            c.release()
            val plain = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h)
            plain.setByteBuffer("csd-0", ByteBuffer.wrap(sps))
            plain.setByteBuffer("csd-1", ByteBuffer.wrap(pps))
            plain.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 4 shl 20)
            val c2 = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            c2.configure(plain, surface, null, 0)
            c2.start()
            return c2
        }
        c.start()
        return c
    }

    private fun feed(data: ByteArray, key: Boolean) {
        val c = codec ?: return
        val idx = c.dequeueInputBuffer(20_000)
        if (idx < 0) {
            // Decoder is behind: drop this frame and resync on the next keyframe.
            Native.requestKeyframe(handle)
            return
        }
        val ib = c.getInputBuffer(idx) ?: return
        ib.clear()
        ib.put(data)
        pts += 16_666
        queuedAt[pts] = System.nanoTime()
        c.queueInputBuffer(idx, 0, data.size, pts, if (key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
    }

    /** Shows each decoded frame the moment it is ready (own thread: no waiting for the next input). */
    private fun startOutput(c: MediaCodec) {
        output = Thread({
            android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_DISPLAY)
            val info = MediaCodec.BufferInfo()
            while (running && codec === c) {
                try {
                    val idx = c.dequeueOutputBuffer(info, 8_000)
                    if (idx >= 0) {
                        queuedAt.remove(info.presentationTimeUs)?.let { decodeUsSum += (System.nanoTime() - it) / 1000 }
                        c.releaseOutputBuffer(idx, true)
                        framesShown++
                    } else if (idx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        val f = c.outputFormat
                        val crop = f.containsKey("crop-right") && f.containsKey("crop-left") && f.containsKey("crop-bottom") && f.containsKey("crop-top")
                        val w = if (crop) f.getInteger("crop-right") - f.getInteger("crop-left") + 1 else f.getInteger(MediaFormat.KEY_WIDTH)
                        val h = if (crop) f.getInteger("crop-bottom") - f.getInteger("crop-top") + 1 else f.getInteger(MediaFormat.KEY_HEIGHT)
                        onSize(w, h)
                    }
                } catch (_: Exception) {
                    break
                }
                if (queuedAt.size > 120) queuedAt.clear()
            }
        }, "yansi-present").also { it.start() }
    }

    private fun release() {
        val c = codec
        codec = null
        output?.join(200)
        output = null
        try { c?.stop() } catch (_: Exception) {}
        try { c?.release() } catch (_: Exception) {}
    }

    companion object {
        /** Split Annex-B data into NAL units, each keeping its 4-byte start code. */
        fun splitNals(d: ByteArray): List<ByteArray> {
            val starts = ArrayList<Int>()
            var i = 0
            while (i + 3 < d.size) {
                if (d[i].toInt() == 0 && d[i + 1].toInt() == 0) {
                    if (d[i + 2].toInt() == 1) { starts.add(i); i += 3; continue }
                    if (d[i + 2].toInt() == 0 && d[i + 3].toInt() == 1) { starts.add(i); i += 4; continue }
                }
                i++
            }
            val out = ArrayList<ByteArray>()
            for ((k, s) in starts.withIndex()) {
                val e = if (k + 1 < starts.size) starts[k + 1] else d.size
                val three = d[s + 2].toInt() == 1
                val body = d.copyOfRange(if (three) s + 3 else s + 4, e)
                out.add(byteArrayOf(0, 0, 0, 1) + body)
            }
            return out
        }
    }
}
