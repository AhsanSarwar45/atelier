package app.atelier.android

import android.annotation.SuppressLint
import android.app.Activity
import android.graphics.Bitmap
import android.graphics.Matrix
import android.graphics.Outline
import android.graphics.Rect
import android.graphics.RectF
import android.net.Uri
import android.os.Build
import android.util.Size
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.ViewOutlineProvider
import android.view.animation.PathInterpolator
import android.widget.FrameLayout
import android.widget.PopupMenu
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
import androidx.core.graphics.Insets
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import java.io.File
import java.util.concurrent.Executors

/**
 * The camera, in a sheet over the lower part of the page, or over its right
 * side where there is little height. This view fills the window, and a tap
 * beside the sheet closes the camera.
 *
 * `done` gets the photo, or null when the user closes the camera. The photo
 * stays over the sheet until [shrink] or [close].
 */
@SuppressLint("ViewConstructor")
class CameraPanel(private val activity: Activity, private val done: (Uri?) -> Unit) : FrameLayout(activity), LifecycleOwner {
    private val registry = LifecycleRegistry(this)
    override val lifecycle: Lifecycle get() = registry
    private val camera = LifecycleCameraController(activity)
    private val worker = Executors.newSingleThreadExecutor()
    private val sheet: View
    private val corner = CORNER * resources.displayMetrics.density
    private var photo: TakenPhoto? = null
    private var options: PopupMenu? = null
    private var hasBothCameras = false
    /** The sheet is beside the page, not below it. */
    private var isBeside = false
    /** The height of the status bar, which a sheet beside the page stays below. */
    private var statusBar = 0
    private var hasOpened = false
    private var hasClosed = false

    init {
        id = R.id.camera
        inflate(activity, R.layout.camera, this)
        sheet = findViewById(R.id.camera_sheet)
        // The corners on the far side are rounded too, but outside the window.
        sheet.outlineProvider = object : ViewOutlineProvider() {
            override fun getOutline(view: View, outline: Outline) {
                val (right, bottom) = if (isBeside) view.width + corner.toInt() to view.height else view.width to view.height + corner.toInt()
                outline.setRoundRect(0, 0, right, bottom, corner)
            }
        }
        sheet.clipToOutline = true
        sheet.isClickable = true
        setOnClickListener { done(null) }

        registry.currentState = Lifecycle.State.RESUMED
        camera.setEnabledUseCases(CameraController.IMAGE_CAPTURE)
        camera.imageCaptureResolutionSelector = ResolutionSelector.Builder()
            .setAspectRatioStrategy(AspectRatioStrategy.RATIO_4_3_FALLBACK_AUTO_STRATEGY)
            .setResolutionStrategy(ResolutionStrategy(SIZE, ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER))
            .build()
        findViewById<PreviewView>(R.id.preview).controller = camera
        findViewById<View>(R.id.close).setOnClickListener { done(null) }
        findViewById<View>(R.id.shutter).setOnClickListener(::takePhoto)
        findViewById<View>(R.id.more).setOnClickListener(::showOptions)
        camera.initializationFuture.addListener({ if (isOn) start() }, ContextCompat.getMainExecutor(activity))
    }

    private val isOn get() = registry.currentState != Lifecycle.State.DESTROYED

    // The sheet's place.

    /** Keeps the buttons clear of what Android draws over the edges of the window. The image goes under it. */
    fun avoid(bars: Insets) {
        val density = resources.displayMetrics.density
        val below = maxOf(EDGE * density, bars.bottom + GAP * density).toInt()
        findViewById<View>(R.id.camera_buttons).setPadding(0, 0, bars.right, below)
        statusBar = bars.top
        requestLayout()
    }

    override fun onMeasure(widthSpec: Int, heightSpec: Int) {
        val (width, height) = MeasureSpec.getSize(widthSpec) to MeasureSpec.getSize(heightSpec)
        isBeside = width > height
        val beside = height - statusBar
        // The whole image, unless little of the page would be left.
        (sheet.layoutParams as LayoutParams).let {
            it.width = if (isBeside) minOf(beside * LONG / SHORT, width / 2) else width
            it.height = if (isBeside) beside else minOf(width * LONG / SHORT, (height * MOST).toInt())
            it.gravity = Gravity.BOTTOM or Gravity.RIGHT
        }
        super.onMeasure(widthSpec, heightSpec)
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        sheet.invalidateOutline()
        if (hasOpened) return
        hasOpened = true
        putAway(sheet, 1f)
        slide(sheet, OPENS_FOR, OPENING, 0f)
    }

    /** Moves a view out of the window, by a part of the sheet's size. */
    private fun putAway(view: View, part: Float) {
        if (isBeside) view.translationX = sheet.width * part else view.translationY = sheet.height * part
    }

    private fun slide(view: View, takes: Long, pace: PathInterpolator, part: Float) = view.animate().setDuration(takes).setInterpolator(pace).apply {
        if (isBeside) translationX(sheet.width * part) else translationY(sheet.height * part)
    }

    // The camera.

    private fun start() {
        try {
            camera.initializationFuture.get()
            val back = camera.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)
            hasBothCameras = back && camera.hasCamera(CameraSelector.DEFAULT_FRONT_CAMERA)
            if (!back) camera.cameraSelector = CameraSelector.DEFAULT_FRONT_CAMERA
            camera.bindToLifecycle(this)
            if (hasBothCameras || hasFlash) findViewById<View>(R.id.more).visibility = View.VISIBLE
        } catch (_: Exception) {
            Toast.makeText(activity, R.string.camera_failed, Toast.LENGTH_LONG).show()
            done(null)
        }
    }

    private val hasFlash get() = camera.cameraInfo?.hasFlashUnit() == true

    private fun showOptions(button: View) = PopupMenu(activity, button).run {
        options = this
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) setForceShowIcon(true)
        if (hasBothCameras) {
            menu.add(R.string.switch_camera).setIcon(R.drawable.ic_switch_camera).setOnMenuItemClickListener {
                val isBack = camera.cameraSelector == CameraSelector.DEFAULT_BACK_CAMERA
                camera.cameraSelector = if (isBack) CameraSelector.DEFAULT_FRONT_CAMERA else CameraSelector.DEFAULT_BACK_CAMERA
                true
            }
        }
        if (hasFlash) {
            val isOn = camera.imageCaptureFlashMode == ImageCapture.FLASH_MODE_ON
            menu.add(R.string.flash).setIcon(R.drawable.ic_flash).setCheckable(true).setChecked(isOn).setOnMenuItemClickListener {
                camera.imageCaptureFlashMode = if (isOn) ImageCapture.FLASH_MODE_OFF else ImageCapture.FLASH_MODE_ON
                true
            }
        }
        show()
    }

    private fun takePhoto(shutter: View) {
        shutter.isEnabled = false
        val failed = {
            shutter.isEnabled = true
            Toast.makeText(activity, R.string.photo_failed, Toast.LENGTH_LONG).show()
        }
        val taken = object : ImageCapture.OnImageCapturedCallback() {
            override fun onCaptureSuccess(image: ImageProxy) {
                val photo = runCatching { image.use(::upright) }.getOrNull()
                if (photo != null) post { if (isOn) show(photo) }
                val file = photo?.let { runCatching { keep(activity, it) }.getOrNull() }
                post {
                    if (hasClosed) return@post
                    if (file != null) return@post done(file)
                    failed()
                    if (photo != null) done(null)
                }
            }

            override fun onError(reason: ImageCaptureException) {
                post { if (isOn) failed() }
            }
        }
        try {
            camera.takePicture(worker, taken)
        } catch (_: IllegalStateException) {
            failed() // The camera is still starting.
        }
    }

    /** Puts the photo over the camera, which is no longer needed. */
    private fun show(taken: Bitmap) {
        val place = RectF(sheet.left.toFloat(), sheet.top.toFloat(), sheet.right.toFloat(), sheet.bottom.toFloat())
        // Two for each corner, clockwise from the top left.
        val corners = FloatArray(8) { if (it < 2 || it in (if (isBeside) 6..7 else 2..3)) corner else 0f }
        photo = TakenPhoto(activity, taken, place, corners).also { addView(it, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)) }
        sheet.visibility = View.INVISIBLE
        stop()
    }

    private fun stop() {
        options?.dismiss()
        registry.currentState = Lifecycle.State.DESTROYED
        camera.unbind()
        worker.shutdown()
    }

    /** Whether a photo was taken, which is over the camera now. */
    val hasPhoto get() = photo != null

    /** Shrinks the photo to its thumbnail in the window, and is gone then. */
    fun shrink(thumbnail: Rect) {
        hasClosed = true
        leaveTouches()
        photo?.shrink(thumbnail, ::remove)
    }

    /** Closes the camera, or puts its photo away. It slides out of the window if it was in view, or is gone at once. */
    fun close(slides: Boolean) {
        hasClosed = true
        if (isOn) stop()
        if (!slides || !hasOpened) return remove()
        leaveTouches()
        slide(photo ?: sheet, CLOSES_FOR, CLOSING, 1f).withEndAction(::remove)
    }

    /** The page takes the touches from here on. */
    private fun leaveTouches() {
        setOnClickListener(null)
        isClickable = false
        sheet.isClickable = false
        for (button in listOf(R.id.close, R.id.shutter, R.id.more)) findViewById<View>(button).isClickable = false
    }

    private fun remove() {
        (parent as? ViewGroup)?.removeView(this)
    }

    companion object {
        /** Enough to read a page of text in, and quickly sent. */
        private val SIZE = Size(2560, 1920)
        private const val QUALITY = 90
        /** The page has read a photo long before this. */
        private const val KEPT_FOR = 60 * 60 * 1000L

        /** The shape of a photo. */
        private const val LONG = 4
        private const val SHORT = 3
        /** The most of the window's height that the sheet takes. */
        private const val MOST = 0.6

        /** In dp: the sheet's corners, the room below the shutter, and the least of it above Android's own buttons. */
        private const val CORNER = 32
        private const val EDGE = 24
        private const val GAP = 8

        private const val OPENS_FOR = 320L
        private const val CLOSES_FOR = 220L
        private val OPENING = PathInterpolator(0.2f, 0f, 0f, 1f)
        private val CLOSING = PathInterpolator(0.3f, 0f, 1f, 1f)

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
