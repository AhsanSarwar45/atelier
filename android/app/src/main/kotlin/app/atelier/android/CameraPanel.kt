package app.atelier.android

import android.annotation.SuppressLint
import android.app.Activity
import android.graphics.Bitmap
import android.graphics.Matrix
import android.net.Uri
import android.util.Size
import android.view.View
import android.widget.FrameLayout
import android.widget.Toast
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.ImageProxy
import androidx.camera.core.resolutionselector.AspectRatioStrategy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.view.CameraController
import androidx.camera.view.LifecycleCameraController
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import java.io.File
import java.util.concurrent.Executors

/** The camera in a part of the window. `done` gets the photo, or null once the user closes it. */
@SuppressLint("ViewConstructor")
class CameraPanel(private val activity: Activity, private val done: (Uri?) -> Unit) : FrameLayout(activity), LifecycleOwner {
    private val registry = LifecycleRegistry(this)
    override val lifecycle: Lifecycle get() = registry
    private val camera = LifecycleCameraController(activity)
    private val worker = Executors.newSingleThreadExecutor()

    init {
        id = R.id.camera
        setBackgroundColor(activity.getColor(android.R.color.black))
        inflate(activity, R.layout.camera, this)
        registry.currentState = Lifecycle.State.RESUMED
        camera.setEnabledUseCases(CameraController.IMAGE_CAPTURE)
        camera.imageCaptureResolutionSelector = ResolutionSelector.Builder()
            .setAspectRatioStrategy(AspectRatioStrategy.RATIO_4_3_FALLBACK_AUTO_STRATEGY)
            .setResolutionStrategy(ResolutionStrategy(SIZE, ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER))
            .build()
        findViewById<PreviewView>(R.id.preview).controller = camera
        findViewById<View>(R.id.close).setOnClickListener { done(null) }
        findViewById<View>(R.id.shutter).setOnClickListener(::takePhoto)
        camera.initializationFuture.addListener({ if (isOpen) start() }, ContextCompat.getMainExecutor(activity))
    }

    private val isOpen get() = registry.currentState != Lifecycle.State.DESTROYED

    private fun start() {
        try {
            camera.initializationFuture.get()
            val back = camera.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)
            val front = camera.hasCamera(CameraSelector.DEFAULT_FRONT_CAMERA)
            if (!back) camera.cameraSelector = CameraSelector.DEFAULT_FRONT_CAMERA
            camera.bindToLifecycle(this)
            if (!back || !front) return
            findViewById<View>(R.id.switch_camera).apply {
                visibility = View.VISIBLE
                setOnClickListener {
                    val isBack = camera.cameraSelector == CameraSelector.DEFAULT_BACK_CAMERA
                    camera.cameraSelector = if (isBack) CameraSelector.DEFAULT_FRONT_CAMERA else CameraSelector.DEFAULT_BACK_CAMERA
                }
            }
        } catch (_: Exception) {
            Toast.makeText(activity, R.string.camera_failed, Toast.LENGTH_LONG).show()
            done(null)
        }
    }

    private fun takePhoto(shutter: View) {
        shutter.isEnabled = false
        val failed = {
            shutter.isEnabled = true
            Toast.makeText(activity, R.string.photo_failed, Toast.LENGTH_LONG).show()
        }
        val taken = object : ImageCapture.OnImageCapturedCallback() {
            override fun onCaptureSuccess(image: ImageProxy) {
                val photo = runCatching { image.use { keep(activity, upright(it)) } }.getOrNull()
                post { if (isOpen) photo?.let(done) ?: failed() }
            }

            override fun onError(reason: ImageCaptureException) {
                post { if (isOpen) failed() }
            }
        }
        try {
            camera.takePicture(worker, taken)
        } catch (_: IllegalStateException) {
            failed() // The camera is still starting.
        }
    }

    fun close() {
        registry.currentState = Lifecycle.State.DESTROYED
        camera.unbind()
        worker.shutdown()
    }

    companion object {
        /** Enough to read a page of text in, and quickly sent. */
        private val SIZE = Size(2560, 1920)
        private const val QUALITY = 90
        /** The page has read a photo long before this. */
        private const val KEPT_FOR = 60 * 60 * 1000L

        /** What the preview showed, turned the way the phone was held: not everything that reads a photo turns it. */
        private fun upright(image: ImageProxy): Bitmap {
            val shown = image.cropRect
            val turn = Matrix().apply { postRotate(image.imageInfo.rotationDegrees.toFloat()) }
            return Bitmap.createBitmap(image.toBitmap(), shown.left, shown.top, shown.width(), shown.height(), turn, true)
        }

        /** Saves a photo where the page can read it, and removes the older ones. */
        fun keep(activity: Activity, photo: Bitmap): Uri {
            val now = System.currentTimeMillis()
            val folder = File(activity.cacheDir, "photos").apply { mkdirs() }
            folder.listFiles()?.filter { now - it.lastModified() > KEPT_FOR }?.forEach(File::delete)
            val file = File(folder, "photo-$now.jpg")
            file.outputStream().use { photo.compress(Bitmap.CompressFormat.JPEG, QUALITY, it) }
            return FileProvider.getUriForFile(activity, "${activity.packageName}.photos", file)
        }
    }
}
