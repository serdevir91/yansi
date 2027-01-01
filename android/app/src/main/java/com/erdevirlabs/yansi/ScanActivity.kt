package com.erdevirlabs.yansi

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageFormat
import android.graphics.Paint
import android.graphics.RectF
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ImageReader
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.util.Size
import android.util.TypedValue
import android.view.Gravity
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.widget.FrameLayout
import android.widget.TextView
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader

/** Full-screen QR scanner. Result: RESULT_OK with the text in "text", or RESULT_CANCELED. */
class ScanActivity : Activity() {
    private val thread = HandlerThread("yansi-scan").apply { start() }
    private val bg = Handler(thread.looper)
    private lateinit var preview: SurfaceView
    private lateinit var hint: TextView
    private var size = Size(1280, 720)
    private var camera: CameraDevice? = null
    private var reader: ImageReader? = null
    private var surfaceReady = false
    private var opening = false
    private var done = false
    private val qr = QRCodeReader()
    private var luma = ByteArray(0)

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        preview = SurfaceView(this)
        // Fill the screen (the picture is portrait here), cropping the longer side.
        val box = object : FrameLayout(this) {
            override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
                super.onLayout(changed, l, t, r, b)
                val (w, h) = Pair(r - l, b - t)
                val k = maxOf(w / size.height.toFloat(), h / size.width.toFloat())
                val (pw, ph) = Pair((size.height * k).toInt(), (size.width * k).toInt())
                preview.layout((w - pw) / 2, (h - ph) / 2, (w + pw) / 2, (h + ph) / 2)
            }
        }
        box.setBackgroundColor(Color.BLACK)
        box.addView(preview)
        box.addView(Frame(this), FrameLayout.LayoutParams(-1, -1))
        fun label(s: String, sp: Float) = TextView(this).apply { text = s; textSize = sp; setTextColor(Color.WHITE); gravity = Gravity.CENTER }
        hint = label("Point the camera at the QR code in Yansi on the other device", 16f).apply { setPadding(dp(32f).toInt(), 0, dp(32f).toInt(), 0) }
        box.addView(hint, FrameLayout.LayoutParams(-1, -2, Gravity.TOP).apply { topMargin = dp(96f).toInt() })
        box.addView(label("Cancel", 16f).apply {
            setPadding(dp(28f).toInt(), dp(14f).toInt(), dp(28f).toInt(), dp(14f).toInt())
            background = android.graphics.drawable.GradientDrawable().apply { cornerRadius = dp(28f); setColor(0xCC16181E.toInt()) }
            setOnClickListener { finish() }
        }, FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL).apply { bottomMargin = dp(64f).toInt() })
        setContentView(box)
        preview.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(h: SurfaceHolder) {}
            override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, hgt: Int) {
                // Ready once the buffers have the camera's size.
                if (w == size.width && hgt == size.height) { surfaceReady = true; open() }
            }
            override fun surfaceDestroyed(h: SurfaceHolder) { surfaceReady = false; close() }
        })
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) prepare()
        else requestPermissions(arrayOf(Manifest.permission.CAMERA), 1)
    }

    override fun onRequestPermissionsResult(code: Int, p: Array<out String>, r: IntArray) {
        if (r.firstOrNull() == PackageManager.PERMISSION_GRANTED) prepare()
        else { setResult(RESULT_CANCELED, Intent().putExtra("error", "Yansi needs the camera to scan. You can type the 6-digit code instead.")); finish() }
    }

    override fun onStop() { super.onStop(); close() }
    override fun onRestart() { super.onRestart(); open() }
    override fun onDestroy() { close(); thread.quitSafely(); super.onDestroy() }

    private val cm by lazy { getSystemService(Context.CAMERA_SERVICE) as CameraManager }
    private var id: String? = null

    private fun prepare() {
        try {
            id = cm.cameraIdList.firstOrNull { cm.getCameraCharacteristics(it)[CameraCharacteristics.LENS_FACING] == CameraCharacteristics.LENS_FACING_BACK }
                ?: cm.cameraIdList.firstOrNull() ?: return fail("This device has no camera.")
            val sizes = cm.getCameraCharacteristics(id!!)[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP]!!.getOutputSizes(ImageFormat.YUV_420_888)
            // About 1280 wide: sharp enough for a code on a screen, quick to read.
            size = sizes.minByOrNull { Math.abs(it.width - 1280) * 4 + Math.abs(it.height - 720) } ?: size
            preview.holder.setFixedSize(size.width, size.height)
            preview.requestLayout()
        } catch (e: Exception) { fail("The camera could not start (${e.message}).") }
    }

    private fun fail(msg: String) { setResult(RESULT_CANCELED, Intent().putExtra("error", msg)); finish() }

    @SuppressLint("MissingPermission")
    private fun open() {
        val cam = id ?: return
        if (!surfaceReady || camera != null || opening || done) return
        opening = true
        try {
            cm.openCamera(cam, object : CameraDevice.StateCallback() {
                override fun onOpened(c: CameraDevice) { opening = false; camera = c; if (!surfaceReady || isFinishing) close() else start(c) }
                override fun onDisconnected(c: CameraDevice) { opening = false; c.close(); if (camera === c) camera = null }
                override fun onError(c: CameraDevice, e: Int) { opening = false; c.close(); camera = null; fail("The camera is not available (error $e).") }
            }, HostBridge.ui)
        } catch (e: Exception) { opening = false; fail("The camera could not start (${e.message}).") }
    }

    @Suppress("DEPRECATION")
    private fun start(c: CameraDevice) {
        val rd = ImageReader.newInstance(size.width, size.height, ImageFormat.YUV_420_888, 2)
        reader = rd
        rd.setOnImageAvailableListener({ r ->
            val img = try { r.acquireLatestImage() } catch (_: IllegalStateException) { null } ?: return@setOnImageAvailableListener
            val text = img.use {
                val p = it.planes[0]
                val n = p.buffer.remaining()
                if (luma.size != n) luma = ByteArray(n)
                p.buffer.get(luma)
                read(p.rowStride, it.width, it.height)
            }
            if (text != null) HostBridge.ui.post { found(text) }
        }, bg)
        val out = listOf(preview.holder.surface, rd.surface)
        try {
            c.createCaptureSession(out, object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(s: CameraCaptureSession) {
                    try {
                        s.setRepeatingRequest(c.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                            out.forEach { addTarget(it) }
                            set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                        }.build(), null, bg)
                    } catch (e: Exception) { Log.w("yansi", "camera", e) }
                }
                override fun onConfigureFailed(s: CameraCaptureSession) = fail("The camera could not start.")
            }, HostBridge.ui)
        } catch (e: Exception) { fail("The camera could not start (${e.message}).") }
    }

    private fun read(stride: Int, w: Int, h: Int): String? {
        // The last row may be shorter than the stride.
        val rows = minOf(h, (luma.size + stride - w) / stride)
        val src = PlanarYUVLuminanceSource(luma, stride, rows, 0, 0, w, rows, false).takeIf { luma.size >= stride * rows } ?: run {
            luma = luma.copyOf(stride * rows); PlanarYUVLuminanceSource(luma, stride, rows, 0, 0, w, rows, false)
        }
        val hints = mapOf(DecodeHintType.TRY_HARDER to true)
        // Dark themes may show inverted codes.
        for (s in listOf(src, src.invert())) try {
            return qr.decode(BinaryBitmap(HybridBinarizer(s)), hints).text
        } catch (_: ReaderException) {} finally { qr.reset() }
        return null
    }

    private fun found(text: String) {
        if (done || isFinishing) return
        if (!text.startsWith("yansi://pair?", ignoreCase = true)) { hint.text = "This QR code is not from Yansi. Open Pair new device in Yansi Host, or Share this screen in Yansi."; return }
        done = true
        preview.performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS)
        setResult(RESULT_OK, Intent().putExtra("text", text))
        finish()
    }

    private fun close() {
        camera?.close(); camera = null
        reader?.close(); reader = null
    }

    /** Darkened screen with a clear square in the middle. */
    private class Frame(ctx: Context) : View(ctx) {
        private val dim = Paint().apply { color = 0x88000000.toInt() }
        private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE; style = Paint.Style.STROKE; strokeWidth = resources.displayMetrics.density * 3 }
        override fun onDraw(c: Canvas) {
            val s = minOf(width, height) * 0.72f
            val r = RectF((width - s) / 2, (height - s) / 2, (width + s) / 2, (height + s) / 2)
            c.drawRect(0f, 0f, width.toFloat(), r.top, dim)
            c.drawRect(0f, r.bottom, width.toFloat(), height.toFloat(), dim)
            c.drawRect(0f, r.top, r.left, r.bottom, dim)
            c.drawRect(r.right, r.top, width.toFloat(), r.bottom, dim)
            c.drawRoundRect(r, 24f, 24f, line)
        }
    }
}
