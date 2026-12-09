package lu.zakaria.zbwhisper

import android.content.Context

/** What the app remembers: where the PC is, its key, and where the bubble was left. */
class Prefs(context: Context) {
    private val prefs = context.getSharedPreferences("zbwhisper", Context.MODE_PRIVATE)

    /** The address shown in ZBWhisper's Settings on the PC, e.g. `http://100.101.102.103:8765`. */
    var address: String
        get() = prefs.getString("address", "") ?: ""
        set(value) {
            // Accept "100.101.102.103:8765" as well as the full address Settings shows.
            val trimmed = value.trim().trimEnd('/')
            val full = if (trimmed.isEmpty() || trimmed.contains("://")) trimmed else "http://$trimmed"
            prefs.edit().putString("address", full).apply()
        }

    var key: String
        get() = prefs.getString("key", "") ?: ""
        set(value) = prefs.edit().putString("key", value.trim()).apply()

    /** Bubble position in pixels; -1 means "not placed yet". */
    var bubbleX: Int
        get() = prefs.getInt("bubble_x", -1)
        set(value) = prefs.edit().putInt("bubble_x", value).apply()

    var bubbleY: Int
        get() = prefs.getInt("bubble_y", -1)
        set(value) = prefs.edit().putInt("bubble_y", value).apply()

    val configured: Boolean
        get() = address.isNotEmpty() && key.isNotEmpty()
}
