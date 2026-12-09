package lu.zakaria.zbwhisper

import android.accessibilityservice.AccessibilityService
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.Bundle
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/**
 * Types a transcript into the text field that has focus, in whatever app is open: the phone's
 * version of the desktop app's synthetic Ctrl+V.
 *
 * It is an accessibility service because that is the one way Android lets an app put text
 * into another app's field without being the keyboard. It ignores every event and only looks
 * at the screen when the bubble hands it a transcript.
 */
class TextInserter : AccessibilityService() {

    override fun onServiceConnected() {
        instance = this
    }

    override fun onUnbind(intent: Intent?): Boolean {
        instance = null
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        instance = null
        super.onDestroy()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() = Unit

    private fun insertText(text: String): Boolean {
        // Searches every window, so the bubble being tapped does not matter.
        val field = findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return false
        if (!field.isEditable) return false
        // A password field reports dots, not its text: rewriting it would destroy it.
        if (field.isPassword) return paste(field, text)

        // An empty field may report its placeholder ("Message") as its text. Some apps say so,
        // some only expose the placeholder as the hint, and some say nothing at all.
        val reported = field.text?.toString().orEmpty()
        val hint = field.hintText?.toString()
        var start = field.textSelectionStart
        var end = field.textSelectionEnd
        // A plain EditText that is empty reports its placeholder as its text and no cursor at
        // all (-1): with real text in it there is always a cursor. WhatsApp's message box does
        // exactly this ("Message", no hint, no flag), so the missing cursor is the tell.
        val noCursorEmpty = start < 0 && end < 0 && reported.isNotEmpty() && field.className == "android.widget.EditText"
        val showingHint = field.isShowingHintText || (hint != null && reported == hint) || noCursorEmpty
        // Any other field that holds text but reports no cursor: paste at its cursor, which
        // can never wipe real text.
        if (!showingHint && reported.isNotEmpty() && start < 0 && end < 0) return paste(field, text)
        val current = if (showingHint) "" else reported
        // Cursor at the very start of a field that seems to hold text: either a placeholder the
        // app did not flag, or real text the user wants to type in front of. Pasting at the
        // cursor is right in both cases, where rewriting the field would keep the placeholder.
        if (!showingHint && current.isNotEmpty() && start == 0 && end == 0) return paste(field, text)
        if (start !in 0..current.length || end !in 0..current.length) {
            start = current.length
            end = current.length
        }
        if (start > end) start = end.also { end = start }

        val before = current.substring(0, start)
        val after = current.substring(end)
        val piece = joinable(before, text)
        val set = Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, before + piece + after)
        }
        if (!field.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, set)) return paste(field, piece)

        // Leave the cursor right after what was typed, as a keyboard would.
        val cursor = before.length + piece.length
        val selection = Bundle().apply {
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, cursor)
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, cursor)
        }
        field.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, selection)
        return true
    }

    /** For fields that refuse to be rewritten: go through the clipboard, like the desktop. */
    private fun paste(field: AccessibilityNodeInfo, text: String): Boolean {
        getSystemService(ClipboardManager::class.java)!!.setPrimaryClip(ClipData.newPlainText("ZBWhisper", text))
        return field.performAction(AccessibilityNodeInfo.ACTION_PASTE)
    }

    companion object {
        @Volatile
        private var instance: TextInserter? = null

        /** The user turned the service on in Android's accessibility settings. */
        val enabled: Boolean
            get() = instance != null

        /** Type `text` at the cursor. False if there is no field to type into. Main thread. */
        fun insert(text: String): Boolean = instance?.runCatching { insertText(text) }?.getOrDefault(false) ?: false

        /** A space between the existing text and the new sentence, unless one is there already. */
        fun joinable(before: String, text: String): String {
            val needsSpace = before.isNotEmpty() && !before.last().isWhitespace() && text.firstOrNull()?.let { it.isLetterOrDigit() } == true
            return if (needsSpace) " $text" else text
        }
    }
}
