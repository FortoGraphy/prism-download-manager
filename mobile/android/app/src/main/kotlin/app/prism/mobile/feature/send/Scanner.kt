package app.prism.mobile.feature.send

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.display.DisplayManager
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Log
import android.util.Size
import android.view.Surface
import android.view.TextureView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlin.math.abs
import kotlin.math.max

internal fun hasCamera(context: Context) = context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
internal fun mayUseCamera(context: Context) = context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

/**
 * The picture of the back camera and the codes in it. The camera is open only while this is on
 * the screen and the app in front. [found] comes for every picture with a code, on the main thread.
 */
@Composable
internal fun Scanner(found: (String) -> Unit, failed: () -> Unit, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val say by rememberUpdatedState(found)
    val no by rememberUpdatedState(failed)
    val eye = remember(context) { Eye(context, { say(it) }, { no() }) }
    LifecycleResumeEffect(eye) {
        eye.open()
        onPauseOrDispose { eye.close() }
    }
    DisposableEffect(eye) { onDispose { eye.end() } }
    AndroidView({ c -> TextureView(c).also { eye.show(it) } }, modifier)
}

/** The camera without a library: one session with the picture for the screen and a small grey one to read. */
private class Eye(private val context: Context, private val found: (String) -> Unit, private val failed: () -> Unit) {
    private val main = Handler(Looper.getMainLooper())
    private val manager = context.getSystemService(CameraManager::class.java)
    private val displays = context.getSystemService(DisplayManager::class.java)
    private var view: TextureView? = null
    private var wanted = false

    // Everything of one opening; touched only on the main thread, frames are read on [thread].
    private var thread: HandlerThread? = null
    private var camera: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var reader: ImageReader? = null
    private var screen: Surface? = null
    private var preview = Size(1280, 720)
    private var turn = 90
    private var opening = 0

    private val turned = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(id: Int) = Unit
        override fun onDisplayRemoved(id: Int) = Unit
        override fun onDisplayChanged(id: Int) = fit()
    }

    init {
        displays.registerDisplayListener(turned, main)
    }

    fun show(v: TextureView) {
        view = v
        v.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(s: SurfaceTexture, w: Int, h: Int) = start()
            override fun onSurfaceTextureSizeChanged(s: SurfaceTexture, w: Int, h: Int) = fit()
            override fun onSurfaceTextureDestroyed(s: SurfaceTexture): Boolean {
                stop()
                return true
            }
            override fun onSurfaceTextureUpdated(s: SurfaceTexture) = Unit
        }
    }

    fun open() {
        wanted = true
        start()
    }

    fun close() {
        wanted = false
        stop()
    }

    fun end() {
        close()
        displays.unregisterDisplayListener(turned)
    }

    private fun sizes(id: String): Pair<Size, Size>? {
        val map = manager.getCameraCharacteristics(id).get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP) ?: return null
        fun best(all: Array<Size>?, wide: Int) = all?.filter { it.width <= 1920 && it.height <= 1440 }?.minByOrNull { abs(it.width - wide) + if (abs(it.width * 9 - it.height * 16) < 32) 0 else 300 }
        return (best(map.getOutputSizes(SurfaceTexture::class.java), 1280) ?: return null) to (best(map.getOutputSizes(ImageFormat.YUV_420_888), 1280) ?: return null)
    }

    @SuppressLint("MissingPermission")
    private fun start() {
        val v = view ?: return
        val texture = v.surfaceTexture ?: return
        if (!wanted || camera != null || thread != null || !mayUseCamera(context)) return
        val turnNow = ++opening
        try {
            val ids = manager.cameraIdList
            val id = ids.firstOrNull { manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK } ?: ids.firstOrNull() ?: return failed()
            val (forScreen, forReading) = sizes(id) ?: return failed()
            preview = forScreen
            turn = manager.getCameraCharacteristics(id).get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
            texture.setDefaultBufferSize(forScreen.width, forScreen.height)
            fit()
            val t = HandlerThread("codes").also { it.start(); thread = it }
            val h = Handler(t.looper)
            val r = ImageReader.newInstance(forReading.width, forReading.height, ImageFormat.YUV_420_888, 2).also { reader = it }
            r.setOnImageAvailableListener(Frames(forReading), h)
            val onScreen = Surface(texture).also { screen = it }
            manager.openCamera(id, object : CameraDevice.StateCallback() {
                override fun onOpened(c: CameraDevice) {
                    if (opening != turnNow) return c.close()
                    camera = c
                    begin(c, onScreen, r.surface, turnNow)
                }

                // Another app took the camera: when it's free again, coming back here opens it.
                override fun onDisconnected(c: CameraDevice) {
                    c.close()
                    if (opening == turnNow) stop()
                }

                override fun onError(c: CameraDevice, error: Int) {
                    Log.w("Prism", "the camera ended with $error")
                    c.close()
                    if (opening == turnNow) {
                        stop()
                        failed()
                    }
                }
            }, main)
        } catch (e: Exception) {
            // CameraAccessException, or an IllegalArgumentException of a camera just unplugged.
            Log.w("Prism", "the camera can't be opened", e)
            stop()
            failed()
        }
    }

    @Suppress("DEPRECATION")
    private fun begin(c: CameraDevice, a: Surface, b: Surface, turnNow: Int) {
        try {
            c.createCaptureSession(listOf(a, b), object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(s: CameraCaptureSession) {
                    if (opening != turnNow) return s.close()
                    session = s
                    try {
                        val ask = c.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
                        ask.addTarget(a)
                        ask.addTarget(b)
                        ask.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                        s.setRepeatingRequest(ask.build(), null, main)
                    } catch (e: CameraAccessException) {
                        failed()
                    } catch (e: IllegalStateException) {
                        // Closed in the meantime.
                    }
                }

                override fun onConfigureFailed(s: CameraCaptureSession) = failed()
            }, main)
        } catch (e: Exception) {
            Log.w("Prism", "the camera shows nothing", e)
            failed()
        }
    }

    private fun stop() {
        opening++
        runCatching { session?.close() }
        runCatching { camera?.close() }
        session = null
        camera = null
        thread?.let { t ->
            val r = reader
            val s = screen
            // The last picture may still be read there.
            Handler(t.looper).post { r?.close() }
            t.quitSafely()
            main.postDelayed({ s?.release() }, 300)
        }
        thread = null
        reader = null
        screen = null
    }

    private inner class Frames(size: Size) : ImageReader.OnImageAvailableListener {
        private val eye = QrReader(size.width, size.height)
        private var bytes = ByteArray(0)

        override fun onImageAvailable(r: ImageReader) {
            val text = try {
                r.acquireLatestImage()?.use { i ->
                    val p = i.planes[0]
                    val b = p.buffer
                    val need = max(p.rowStride * i.height, b.remaining())
                    if (bytes.size < need) bytes = ByteArray(need)
                    b.get(bytes, 0, b.remaining())
                    eye.read(bytes, p.rowStride)
                }
            } catch (e: IllegalStateException) {
                null
            }
            if (text != null) main.post { if (wanted) found(text) }
        }
    }

    /** Fills the view with the picture, upright whichever way the device is held. */
    private fun fit() {
        val v = view ?: return
        val w = v.width.toFloat()
        val h = v.height.toFloat()
        if (w == 0f || h == 0f) return
        val degrees = when (v.display?.rotation) {
            Surface.ROTATION_90 -> 90
            Surface.ROTATION_180 -> 180
            Surface.ROTATION_270 -> 270
            else -> 0
        }
        // The system turns the picture for a device held the usual way and stretches it over the view.
        val lying = turn % 180 == 0
        val pw = (if (lying) preview.width else preview.height).toFloat()
        val ph = (if (lying) preview.height else preview.width).toFloat()
        val m = Matrix()
        m.postScale(pw / w, ph / h, w / 2, h / 2)
        m.postRotate(-degrees.toFloat(), w / 2, h / 2)
        val (sw, sh) = if (degrees % 180 == 0) pw to ph else ph to pw
        val k = max(w / sw, h / sh)
        m.postScale(k, k, w / 2, h / 2)
        v.setTransform(m)
    }
}
