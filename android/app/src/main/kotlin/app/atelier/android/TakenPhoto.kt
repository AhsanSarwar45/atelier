package app.atelier.android

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Shader
import android.view.View
import android.view.animation.PathInterpolator

/**
 * A photo that was just taken. It covers the camera, and then shrinks to its
 * thumbnail on the page. `from` is the place of the camera in this view, and
 * `corners` are its radii, as `Path.addRoundRect` takes them.
 */
@SuppressLint("ViewConstructor")
class TakenPhoto(context: Context, private val photo: Bitmap, private val from: RectF, private val corners: FloatArray) : View(context) {
    private val place = RectF(from)
    private val radii = corners.copyOf()
    private val shape = Path()
    private val fit = Matrix()
    private val image = BitmapShader(photo, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP)
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    private var moves: ValueAnimator? = null

    init {
        photo.setHasMipMap(true) // It is drawn at a fraction of its size.
    }

    /** `to` is in the window, as this view is. */
    fun shrink(to: Rect, gone: () -> Unit) {
        val thumbnail = RectF(to)
        val corner = THUMBNAIL_CORNER * resources.displayMetrics.density
        moves = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = SHRINKS_FOR
            interpolator = PathInterpolator(0.3f, 0f, 0.1f, 1f)
            addUpdateListener {
                val part = it.animatedFraction
                fun between(start: Float, end: Float) = start + (end - start) * part
                place.set(
                    between(from.left, thumbnail.left), between(from.top, thumbnail.top),
                    between(from.right, thumbnail.right), between(from.bottom, thumbnail.bottom),
                )
                for (at in radii.indices) radii[at] = between(corners[at], corner)
                invalidate()
            }
            addListener(object : AnimatorListenerAdapter() {
                override fun onAnimationEnd(animation: Animator) = gone()
            })
            start()
        }
    }

    override fun onDraw(canvas: Canvas) {
        // As large as covers the place, from its middle: the page crops its thumbnail so too.
        val scale = maxOf(place.width() / photo.width, place.height() / photo.height)
        fit.setScale(scale, scale)
        fit.postTranslate(place.centerX() - photo.width * scale / 2, place.centerY() - photo.height * scale / 2)
        image.setLocalMatrix(fit)
        paint.shader = image
        shape.rewind()
        shape.addRoundRect(place, radii, Path.Direction.CW)
        canvas.drawPath(shape, paint)
    }

    override fun onDetachedFromWindow() {
        super.onDetachedFromWindow()
        moves?.removeAllListeners()
        moves?.cancel()
    }

    private companion object {
        const val SHRINKS_FOR = 420L
        /** The page's own, in `attachment-tile.tsx`. */
        const val THUMBNAIL_CORNER = 4
    }
}
