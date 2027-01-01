package com.erdevirlabs.yansi

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.PowerManager
import android.util.DisplayMetrics
import android.util.Log
import android.view.Display

/**
 * Shares this phone's screen: holds the screen-capture permission, runs the Rust host and
 * encodes while a viewer is connected. Ends with "Stop", or when Android ends the capture
 * (from Android 15 on also when the phone is locked).
 */
class ShareService : Service() {
    private var projection: MediaProjection? = null
    private var vd: VirtualDisplay? = null
    private lateinit var dm: DisplayManager
    private val worker = HandlerThread("yansi-share").apply { start() }
    private val bg = Handler(worker.looper)
    private val lock = Any()
    private var enc: ScreenEncoder? = null
    /** What the viewer asked for: picture size relative to the screen, fps, kbit/s. */
    private var scale = 1f
    private var fps = 60
    private var kbps = 8000
    /** Screen size the encoder was made for. */
    private var encFor = Pair(0, 0)
    private var multicast: WifiManager.MulticastLock? = null
    private var wifi: WifiManager.WifiLock? = null
    private var screenOn: PowerManager.WakeLock? = null
    private var stopping = false

    override fun onBind(i: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == STOP) { end(); return START_NOT_STICKY }
        val data = @Suppress("DEPRECATION") intent?.getParcelableExtra<Intent>("data")
        // Android wants the notification up before the capture starts.
        val n = notification()
        try {
            if (Build.VERSION.SDK_INT >= 29) startForeground(NOTE_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION) else startForeground(NOTE_ID, n)
        } catch (e: SecurityException) {
            // Started again by Android after a crash: the permission to capture is gone.
            Log.w("yansi", "sharing needs to be allowed again", e)
            stopSelf()
            return START_NOT_STICKY
        }
        if (data == null || projection != null) { if (projection == null) end(); return START_NOT_STICKY }
        try { begin(data) } catch (e: Exception) { Log.e("yansi", "cannot share the screen", e); end() }
        return START_NOT_STICKY
    }

    private fun begin(data: Intent) {
        HostBridge.init(this)
        dm = getSystemService(Context.DISPLAY_SERVICE) as DisplayManager
        val mp = (getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager).getMediaProjection(Activity.RESULT_OK, data)
            ?: throw IllegalStateException("no projection")
        projection = mp
        mp.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() { HostBridge.ui.post { end() } }
        }, HostBridge.ui)
        val (w, h) = screenSize()
        // One display for the whole time (Android allows one per permission). It costs nothing
        // while it has no surface.
        vd = mp.createVirtualDisplay("Yansi", w, h, density(), DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, null, null, null)
        dm.registerDisplayListener(rotation, bg)
        val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        // Without it phones drop the broadcasts other devices search with.
        multicast = wm.createMulticastLock("yansi").apply { setReferenceCounted(false); acquire() }
        HostBridge.sharing = this
        Native.hostStart()
        if (HostBridge.status().getJSONArray("devices").length() == 0) Native.hostAction(Native.HOST_PAIR)
        HostBridge.call(13, 0, 0, 0f, 0f, null)
    }

    private fun end() {
        if (stopping) return
        stopping = true
        HostBridge.sharing = null
        Thread {
            Native.hostStop()
            stopEncoder()
            vd?.release()
            projection?.stop()
            HostBridge.call(13, 0, 0, 0f, 0f, null)
        }.start()
        viewing(false)
        multicast?.release()
        if (::dm.isInitialized) dm.unregisterDisplayListener(rotation)
        @Suppress("DEPRECATION") stopForeground(true)
        stopSelf()
    }

    override fun onDestroy() {
        end()
        worker.quitSafely()
        super.onDestroy()
    }

    // ---- called by the Rust host (any thread) ----

    @Suppress("DEPRECATION")
    private fun metrics() = DisplayMetrics().also { dm.getDisplay(Display.DEFAULT_DISPLAY).getRealMetrics(it) }
    fun screenSize(): Pair<Int, Int> = metrics().let { Pair(it.widthPixels, it.heightPixels) }
    private fun density() = metrics().densityDpi

    fun startEncoder(w: Int, h: Int, fps: Int, kbps: Int): Boolean = synchronized(lock) {
        this.scale = w.toFloat() / screenSize().first
        this.fps = fps
        this.kbps = kbps
        make()
    }

    fun stopEncoder() = synchronized(lock) {
        try { vd?.surface = null } catch (_: Exception) {}
        enc?.release()
        enc = null
    }

    private fun make(): Boolean = synchronized(lock) {
        stopEncoder()
        val display = vd ?: return false
        val (sw, sh) = screenSize()
        encFor = Pair(sw, sh)
        return try {
            val e = ScreenEncoder((sw * scale).toInt(), (sh * scale).toInt(), fps, kbps)
            enc = e
            display.resize(e.width, e.height, density())
            display.surface = e.surface
            true
        } catch (e: Exception) {
            Log.e("yansi", "screen encoder", e)
            false
        }
    }

    fun bitrate(kbps: Int) = synchronized(lock) { this.kbps = kbps; enc?.bitrate(kbps); Unit }

    fun keyframe() = synchronized(lock) {
        val e = enc ?: return
        e.requestKeyframe()
        // On a still screen nothing would come out: draw the screen into the encoder again.
        bg.postDelayed({
            synchronized(lock) {
                if (enc === e && System.nanoTime() - e.lastOut > 60_000_000) {
                    try { vd?.surface = null; vd?.surface = e.surface } catch (_: Exception) {}
                    e.requestKeyframe()
                }
            }
        }, 60)
        Unit
    }

    /** Turned phone: a new encoder with the new shape. Viewers follow the picture size. */
    private val rotation = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(id: Int) {}
        override fun onDisplayRemoved(id: Int) {}
        override fun onDisplayChanged(id: Int) {
            if (id != Display.DEFAULT_DISPLAY) return
            synchronized(lock) { if (enc != null && screenSize() != encFor) make() }
        }
    }

    /** Screen stays on while somebody watches: locking the phone would end the sharing. */
    @Suppress("DEPRECATION")
    fun viewing(on: Boolean) {
        synchronized(lock) {
            if (on && screenOn == null) {
                screenOn = (getSystemService(Context.POWER_SERVICE) as PowerManager)
                    .newWakeLock(PowerManager.SCREEN_BRIGHT_WAKE_LOCK or PowerManager.ACQUIRE_CAUSES_WAKEUP, "yansi:viewing").apply { acquire() }
                val mode = if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF
                wifi = (applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager).createWifiLock(mode, "yansi").apply { acquire() }
            } else if (!on) {
                screenOn?.release(); screenOn = null
                wifi?.release(); wifi = null
            }
        }
    }

    // ---- notification ----

    private var lastViewer: String? = ""

    fun updateNotification() {
        if (stopping) return
        val viewer = viewer()
        if (viewer == lastViewer) return
        (getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).notify(NOTE_ID, notification())
    }

    private fun viewer(): String? = if (HostBridge.sharing == null) null else HostBridge.status().optString("viewer", "").takeIf { it.isNotEmpty() && it != "null" }

    private fun notification(): Notification {
        lastViewer = viewer()
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(NotificationChannel("share", "Screen sharing", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 1, Intent(this, ShareService::class.java).setAction(STOP), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, "share")
            .setSmallIcon(android.R.drawable.ic_menu_share)
            .setContentTitle(lastViewer?.let { "$it is viewing this screen" } ?: "Screen sharing is on")
            .setContentText(if (lastViewer != null) "Everything on this screen is visible there." else "Only paired devices can connect.")
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Stop sharing", stop).build())
            .build()
    }

    companion object {
        const val STOP = "stop"
        private const val NOTE_ID = 7
        fun stop(ctx: Context) { ctx.startService(Intent(ctx, ShareService::class.java).setAction(STOP)) }
    }
}
