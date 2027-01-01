package com.erdevirlabs.yansi

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.Surface
import java.nio.ByteBuffer

/**
 * Hardware H.264 encoder fed by [surface]. Pictures go to the Rust host as they come out.
 * Keyframes only on request, no B-frames, parameter sets in front of every keyframe.
 */
class ScreenEncoder(w: Int, h: Int, private val fps: Int, kbps: Int) {
    val width: Int
    val height: Int
    private val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
    val surface: Surface
    @Volatile private var running = true
    /** When the last picture came out, to tell a still screen (System.nanoTime). */
    @Volatile var lastOut = 0L
        private set
    private var config: ByteArray? = null
    private val drain: Thread

    init {
        val caps = codec.codecInfo.getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_AVC)
        val v = caps.videoCapabilities
        // Fit what this encoder takes (size limits and alignment), keeping the shape.
        var k = 1.0
        while (k > 0.3 && !v.isSizeSupported(align(w * k, v.widthAlignment), align(h * k, v.heightAlignment))) k -= 0.05
        width = align(w * k, v.widthAlignment)
        height = align(h * k, v.heightAlignment)
        val rate = (kbps.toLong() * 1000).coerceIn(v.bitrateRange.lower.toLong(), v.bitrateRange.upper.toLong()).toInt()
        try {
            configure(format(rate).apply {
                if (caps.encoderCapabilities.isBitrateModeSupported(MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR))
                    setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR)
                setInteger(MediaFormat.KEY_PRIORITY, 0)
                setInteger(MediaFormat.KEY_LATENCY, 1)
                if (Build.VERSION.SDK_INT >= 29) setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            })
        } catch (e: Exception) {
            Log.w("yansi", "encoder refused the low-latency settings, using plain ones", e)
            codec.reset()
            configure(format(rate))
        }
        surface = codec.createInputSurface()
        codec.start()
        drain = Thread({ drainLoop() }, "yansi-encode").also { it.start() }
    }

    private fun align(v: Double, to: Int) = maxOf(to, (Math.round(v / to) * to).toInt())

    private fun format(rate: Int) = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
        setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
        setInteger(MediaFormat.KEY_BIT_RATE, rate)
        setInteger(MediaFormat.KEY_FRAME_RATE, fps)
        setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 3600)
        // A still screen sends no pictures: repeat the last one so it sharpens up.
        setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000)
        // The viewers convert with BT.709 limited range.
        setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
        setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
        setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
        // 90 and 120 Hz screens: no more pictures than the viewer asked for.
        if (Build.VERSION.SDK_INT >= 29) setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps.toFloat())
    }

    private fun configure(f: MediaFormat) = codec.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)

    fun requestKeyframe() = param(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0)
    fun bitrate(kbps: Int) = param(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, kbps * 1000)

    private fun param(key: String, v: Int) {
        try { if (running) codec.setParameters(Bundle().apply { putInt(key, v) }) } catch (_: IllegalStateException) {}
    }

    private fun drainLoop() {
        android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_DISPLAY)
        val info = MediaCodec.BufferInfo()
        while (running) {
            try {
                val i = codec.dequeueOutputBuffer(info, 20_000)
                if (i < 0) continue
                val buf = codec.getOutputBuffer(i)
                if (buf != null && info.size > 0) emit(buf, info)
                codec.releaseOutputBuffer(i, false)
            } catch (e: IllegalStateException) {
                if (running) Log.w("yansi", "encoder stopped", e)
                break
            }
        }
    }

    private fun emit(buf: ByteBuffer, info: MediaCodec.BufferInfo) {
        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
            config = ByteArray(info.size).also { buf.position(info.offset); buf.get(it) }
            return
        }
        val age = System.nanoTime() / 1000 - info.presentationTimeUs
        val key = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
        val sets = config
        lastOut = System.nanoTime()
        if (key && sets != null && !startsWithSps(buf, info.offset, info.size)) {
            val whole = ByteBuffer.allocateDirect(sets.size + info.size)
            whole.put(sets)
            buf.position(info.offset); buf.limit(info.offset + info.size)
            whole.put(buf)
            Native.hostFrame(whole, 0, sets.size + info.size, true, age)
        } else {
            Native.hostFrame(buf, info.offset, info.size, key, age)
        }
    }

    private fun startsWithSps(b: ByteBuffer, off: Int, size: Int): Boolean {
        // 00 00 01 xx or 00 00 00 01 xx
        val at = if (size > 5 && b.get(off + 2).toInt() == 1) off + 3 else off + 4
        return size > 5 && (b.get(at).toInt() and 0x1F) == 7
    }

    fun release() {
        running = false
        if (Thread.currentThread() !== drain) drain.join(500)
        try { codec.stop() } catch (_: Exception) {}
        codec.release()
        surface.release()
    }
}
