package lu.zakaria.zbwhisper

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import kotlin.concurrent.thread

/** Setup: where the PC is, the permissions the bubble needs, and the switch for the bubble. */
class MainActivity : Activity() {

    private lateinit var prefs: Prefs
    private lateinit var address: EditText
    private lateinit var key: EditText
    private lateinit var connection: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        prefs = Prefs(this)
        address = findViewById(R.id.address)
        key = findViewById(R.id.key)
        connection = findViewById(R.id.connection)
        address.setText(prefs.address)
        key.setText(prefs.key)
        keepClearOfSystemBars()

        findViewById<Button>(R.id.test).setOnClickListener { testConnection() }
        findViewById<Button>(R.id.micButton).setOnClickListener {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQUEST_MIC)
        }
        findViewById<Button>(R.id.notifyButton).setOnClickListener {
            if (Build.VERSION.SDK_INT >= 33) requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQUEST_NOTIFY)
        }
        findViewById<Button>(R.id.overlayButton).setOnClickListener {
            startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:$packageName")))
        }
        findViewById<Button>(R.id.typingButton).setOnClickListener {
            startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        }
        findViewById<Button>(R.id.appInfo).setOnClickListener {
            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
        }
        findViewById<Button>(R.id.bubble).setOnClickListener { toggleBubble() }
    }

    override fun onResume() {
        super.onResume()
        refresh()
    }

    override fun onPause() {
        save()
        super.onPause()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        refresh()
    }

    private fun save() {
        prefs.address = address.text.toString()
        prefs.key = key.text.toString()
    }

    private fun testConnection() {
        save()
        connection.setTextColor(getColor(R.color.text_muted))
        connection.text = "Checking…"
        val client = ZbClient(prefs.address, prefs.key)
        thread {
            val result = runCatching { client.health() }
            runOnUiThread {
                result.fold(
                    onSuccess = {
                        val ready = it.state == "ready"
                        connection.setTextColor(getColor(if (ready) R.color.ok else R.color.text_muted))
                        connection.text = if (ready) "Connected · ${it.modelId}" else "Connected, but the model is ${it.state}."
                    },
                    onFailure = {
                        connection.setTextColor(getColor(R.color.danger))
                        connection.text = it.message
                    },
                )
            }
        }
    }

    private fun toggleBubble() {
        save()
        if (BubbleService.running) {
            BubbleService.stop(this)
        } else {
            when {
                !hasMic() -> requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQUEST_MIC)
                !Settings.canDrawOverlays(this) ->
                    startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:$packageName")))
                // Started while this screen is in front: Android only lets a microphone service
                // begin from the foreground.
                else -> BubbleService.start(this)
            }
        }
        // The service flips its flag as it starts or stops.
        findViewById<View>(R.id.bubble).postDelayed({ refresh() }, 300)
    }

    private fun refresh() {
        row(R.id.micState, R.id.micButton, "Microphone", hasMic())
        row(R.id.overlayState, R.id.overlayButton, "Show the bubble over other apps", Settings.canDrawOverlays(this))
        val typing = typingEnabled()
        row(R.id.typingState, R.id.typingButton, "Type into other apps", typing)
        findViewById<View>(R.id.typingHint).visibility = if (typing) View.GONE else View.VISIBLE
        findViewById<View>(R.id.appInfo).visibility = if (typing) View.GONE else View.VISIBLE
        val notify = Build.VERSION.SDK_INT < 33 ||
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
        row(R.id.notifyState, R.id.notifyButton, "Notification (with a Stop button)", notify)
        findViewById<Button>(R.id.bubble).text = if (BubbleService.running) "Stop the bubble" else "Start the bubble"
    }

    private fun row(labelId: Int, buttonId: Int, label: String, granted: Boolean) {
        findViewById<TextView>(labelId).text = if (granted) "$label  ✓" else label
        findViewById<View>(buttonId).visibility = if (granted) View.GONE else View.VISIBLE
    }

    private fun hasMic() = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    /** Read from Android's settings, so it is right even before the service has connected. */
    private fun typingEnabled(): Boolean {
        val enabled = Settings.Secure.getString(contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty()
        return TextInserter.enabled || enabled.split(':').any { it.startsWith("$packageName/") }
    }

    /** Android 15 draws apps edge to edge: pad the content so nothing hides under the bars. */
    private fun keepClearOfSystemBars() {
        val content = findViewById<View>(R.id.content)
        val (left, right, bottom) = Triple(content.paddingLeft, content.paddingRight, content.paddingBottom)
        findViewById<View>(R.id.root).setOnApplyWindowInsetsListener { _, insets ->
            val (top, below) = if (Build.VERSION.SDK_INT >= 30) {
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.ime())
                bars.top to bars.bottom
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetTop to insets.systemWindowInsetBottom
            }
            content.setPadding(left, top, right, bottom + below)
            insets
        }
    }

    companion object {
        private const val REQUEST_MIC = 1
        private const val REQUEST_NOTIFY = 2
    }
}
