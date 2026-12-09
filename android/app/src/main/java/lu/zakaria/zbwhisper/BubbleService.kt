package lu.zakaria.zbwhisper

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.graphics.PixelFormat
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.view.WindowManager
import android.widget.Toast
import java.util.concurrent.Executors
import kotlin.math.abs

/**
 * Owns the bubble, the microphone and the trip to the PC.
 *
 * It runs as a foreground service of type `microphone`, started from the app while it is on
 * screen: that is what lets it keep recording while another app is in front. Hold the bubble
 * and talk, let go to send, or tap to start and tap again to stop. Slide it right away to
 * move it; it snaps to the nearest edge.
 */
class BubbleService : Service() {

    private lateinit var windowManager: WindowManager
    private lateinit var bubble: BubbleView
    private lateinit var params: WindowManager.LayoutParams
    private lateinit var prefs: Prefs
    private val main = Handler(Looper.getMainLooper())
    private val network = Executors.newSingleThreadExecutor()
    private var recorder: Recorder? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        prefs = Prefs(this)
        windowManager = getSystemService(WindowManager::class.java)!!
        startForeground(NOTIFICATION_ID, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
        addBubble()
        running = true
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) stopSelf()
        // Not sticky: Android may not let a microphone service restart from the background.
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = false
        recorder?.halt()
        recorder = null
        main.removeCallbacksAndMessages(null)
        network.shutdownNow()
        runCatching { windowManager.removeView(bubble) }
        super.onDestroy()
    }

    // --- The bubble on screen -------------------------------------------------------------

    @SuppressLint("ClickableViewAccessibility") // Touches are handled by hand below.
    private fun addBubble() {
        bubble = BubbleView(this)
        params = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            // Never take focus: the text field in the app below has to keep it.
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            val screen = resources.displayMetrics
            x = prefs.bubbleX.takeIf { it >= 0 } ?: (screen.widthPixels - sizePx())
            y = prefs.bubbleY.takeIf { it >= 0 } ?: (screen.heightPixels * 0.35f).toInt()
        }

        // One touch can mean three things, told apart as it happens:
        //  - hold, talk, let go: push to talk, sent on release (like Ctrl+Win on the desktop)
        //  - a quick tap: recording starts and keeps going until the next tap (long dictations)
        //  - press and slide straight away: move the bubble, and the recording just begun is dropped
        // Recording starts on touch-down, so the first word is never cut off.
        val slop = ViewConfiguration.get(this).scaledTouchSlop
        var downX = 0f
        var downY = 0f
        var downAt = 0L
        var startX = 0
        var startY = 0
        var dragging = false
        var startedByThisTouch = false
        var endsRecording = false
        bubble.setOnTouchListener { _, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = event.rawX; downY = event.rawY
                    downAt = event.eventTime
                    startX = params.x; startY = params.y
                    dragging = false
                    startedByThisTouch = false
                    endsRecording = bubble.state == BubbleView.State.RECORDING
                    if (!endsRecording && bubble.state != BubbleView.State.SENDING) {
                        startedByThisTouch = startRecording()
                    }
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = event.rawX - downX
                    val dy = event.rawY - downY
                    // Only an early slide is a drag: a finger held for a while drifts a little.
                    val early = event.eventTime - downAt < DRAG_WINDOW_MS
                    if (!dragging && early && !endsRecording && (abs(dx) > slop || abs(dy) > slop)) {
                        dragging = true
                        if (startedByThisTouch) cancelRecording()
                    }
                    if (dragging) {
                        params.x = startX + dx.toInt()
                        params.y = startY + dy.toInt()
                        windowManager.updateViewLayout(bubble, params)
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> when {
                    dragging -> snapToEdge()
                    endsRecording -> stopAndSend()
                    // Held long enough to be push-to-talk: send now. A quick tap keeps recording.
                    startedByThisTouch && event.eventTime - downAt >= HOLD_MS -> stopAndSend()
                }
            }
            true
        }
        windowManager.addView(bubble, params)
    }

    private fun sizePx() = (BubbleView.SIZE_DP * resources.displayMetrics.density).toInt()

    private fun snapToEdge() {
        val screen = resources.displayMetrics
        params.x = if (params.x + sizePx() / 2 < screen.widthPixels / 2) 0 else screen.widthPixels - sizePx()
        params.y = params.y.coerceIn(0, screen.heightPixels - sizePx())
        windowManager.updateViewLayout(bubble, params)
        prefs.bubbleX = params.x
        prefs.bubbleY = params.y
    }

    // --- Dictation ------------------------------------------------------------------------

    /** Returns whether recording started. */
    private fun startRecording(): Boolean {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            fail("Allow the microphone in the ZBWhisper app first.")
            return false
        }
        if (!prefs.configured) {
            fail("Add your PC's address and key in the ZBWhisper app first.")
            return false
        }
        val recorder = Recorder { level ->
            main.post {
                if (bubble.state == BubbleView.State.RECORDING) bubble.level = level
                if (this.recorder?.full == true) stopAndSend()
            }
        }
        try {
            recorder.start()
        } catch (e: Exception) {
            fail(e.message ?: "The microphone is not available.")
            return false
        }
        this.recorder = recorder
        bubble.state = BubbleView.State.RECORDING
        bubble.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
        return true
    }

    /** The touch turned out to be a drag: drop what was recorded, without a word to the PC. */
    private fun cancelRecording() {
        recorder?.halt()
        recorder = null
        bubble.state = BubbleView.State.IDLE
    }

    private fun stopAndSend() {
        val recorder = recorder ?: return
        this.recorder = null
        val tooShort = recorder.durationMs < MIN_MS
        val wav = recorder.stop()
        bubble.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
        if (tooShort) {
            bubble.state = BubbleView.State.IDLE
            return
        }
        bubble.state = BubbleView.State.SENDING
        val client = ZbClient(prefs.address, prefs.key)
        network.execute {
            val result = runCatching { client.transcribe(wav) }
            main.post {
                result.fold(
                    onSuccess = { deliver(it.text) },
                    onFailure = { fail(it.message ?: "Something went wrong.") },
                )
            }
        }
    }

    private fun deliver(text: String) {
        if (text.isBlank()) return fail("Nothing heard. Check the microphone.")
        if (!TextInserter.insert(text)) {
            // No text field in focus (or typing is off): keep it on the clipboard instead.
            getSystemService(ClipboardManager::class.java)!!.setPrimaryClip(ClipData.newPlainText("ZBWhisper", text))
            toast(if (TextInserter.enabled) "No text field in focus. Copied instead." else "Copied. Turn on ZBWhisper typing to type it for you.")
        }
        flash(BubbleView.State.DONE, 700)
    }

    private fun fail(message: String) {
        toast(message)
        flash(BubbleView.State.ERROR, 1_500)
    }

    private fun flash(state: BubbleView.State, ms: Long) {
        bubble.state = state
        main.postDelayed({ if (bubble.state == state) bubble.state = BubbleView.State.IDLE }, ms)
    }

    private fun toast(message: String) = Toast.makeText(this, message, Toast.LENGTH_LONG).show()

    // --- The notification a foreground service must show ------------------------------------

    private fun notification(): Notification {
        val manager = getSystemService(NotificationManager::class.java)!!
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.notification_channel), NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val stop = PendingIntent.getService(
            this, 1, Intent(this, BubbleService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(getColor(R.color.signal))
            .setContentTitle(getString(R.string.notification_title))
            .setContentText(getString(R.string.notification_text))
            .setContentIntent(open)
            .addAction(Notification.Action.Builder(null, getString(R.string.notification_stop), stop).build())
            .setOngoing(true)
            .build()
    }

    companion object {
        private const val CHANNEL = "bubble"
        private const val NOTIFICATION_ID = 1
        private const val ACTION_STOP = "lu.zakaria.zbwhisper.STOP"

        /** Shorter than this is an accidental double tap, not speech. Same as the desktop. */
        private const val MIN_MS = 300L

        /** Released after at least this long: push-to-talk, send. Sooner: a tap, keep recording. */
        private const val HOLD_MS = 350L

        /** A slide in the first moments of a touch moves the bubble; later it is just drift. */
        private const val DRAG_WINDOW_MS = 250L

        @Volatile
        var running = false
            private set

        fun start(context: Context) = context.startForegroundService(Intent(context, BubbleService::class.java))

        fun stop(context: Context) = context.stopService(Intent(context, BubbleService::class.java))
    }
}
