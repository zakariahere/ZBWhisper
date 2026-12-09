package lu.zakaria.zbwhisper

import android.content.Context
import android.graphics.Canvas
import android.graphics.Outline
import android.graphics.Paint
import android.graphics.RectF
import android.os.SystemClock
import android.view.View
import android.view.ViewOutlineProvider
import kotlin.math.min

/**
 * The floating bubble: the ZB mark on a graphite disc. The ring around it says what is
 * happening, so a glance is enough:
 *
 *  - idle: a thin grey ring
 *  - recording: an electric-blue ring with a halo that swells with your voice
 *  - sending: a blue arc running round while the PC writes
 *  - done / error: a short green or red flash
 */
class BubbleView(context: Context) : View(context) {

    enum class State { IDLE, RECORDING, SENDING, DONE, ERROR }

    var state = State.IDLE
        set(value) {
            field = value
            if (value != State.RECORDING) level = 0f
            invalidate()
        }

    /** Voice loudness, 0..1. Smoothed so the halo breathes instead of flickering. */
    var level = 0f
        set(value) {
            field = if (value > field) field * 0.4f + value * 0.6f else field * 0.85f + value * 0.15f
            invalidate()
        }

    private val density = resources.displayMetrics.density
    private val mark = context.getDrawable(R.drawable.zb_mark)!!
    private val disc = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = context.getColor(R.color.graphite) }
    private val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val halo = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = context.getColor(R.color.signal) }
    private val arc = RectF()

    init {
        contentDescription = context.getString(R.string.bubble_description)
        // A soft shadow so the bubble reads on light and dark apps alike. With no background
        // drawable, the view needs to be told the shadow's shape: the disc.
        outlineProvider = object : ViewOutlineProvider() {
            override fun getOutline(view: View, outline: Outline) {
                val inset = (HALO_DP * density).toInt()
                outline.setOval(inset, inset, view.width - inset, view.height - inset)
            }
        }
        elevation = 6 * density
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val size = (SIZE_DP * density).toInt()
        setMeasuredDimension(size, size)
    }

    override fun onDraw(canvas: Canvas) {
        val cx = width / 2f
        val cy = height / 2f
        // The halo needs room to grow: the disc is smaller than the view.
        val radius = min(width, height) / 2f - HALO_DP * density

        if (state == State.RECORDING) {
            halo.alpha = (60 + 120 * level).toInt()
            canvas.drawCircle(cx, cy, radius + HALO_DP * density * (0.25f + 0.75f * level), halo)
        }

        canvas.drawCircle(cx, cy, radius, disc)

        val stroke = if (state == State.IDLE) 1.5f * density else 3f * density
        ring.strokeWidth = stroke
        ring.color = context.getColor(
            when (state) {
                State.IDLE -> R.color.rule
                State.RECORDING, State.SENDING -> R.color.signal
                State.DONE -> R.color.ok
                State.ERROR -> R.color.danger
            },
        )
        val r = radius - stroke / 2
        if (state == State.SENDING) {
            // One full turn every 900 ms.
            val angle = (SystemClock.uptimeMillis() % 900) / 900f * 360f
            arc.set(cx - r, cy - r, cx + r, cy + r)
            canvas.drawArc(arc, angle, 100f, false, ring)
            postInvalidateOnAnimation()
        } else {
            canvas.drawCircle(cx, cy, r, ring)
        }

        // The mark sits on a 2:1 canvas; keep it inside the disc with some air.
        val markWidth = radius * 1.25f
        val markHeight = markWidth / 2
        mark.setBounds(
            (cx - markWidth / 2).toInt(),
            (cy - markHeight / 2).toInt(),
            (cx + markWidth / 2).toInt(),
            (cy + markHeight / 2).toInt(),
        )
        mark.alpha = if (state == State.SENDING) 150 else 255
        mark.draw(canvas)
    }

    companion object {
        /** Whole view, halo included. The disc itself is 56 dp, the size of a standard FAB. */
        const val SIZE_DP = 80
        const val HALO_DP = 12
    }
}
