package app.pidroid.restore

import android.content.Intent
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.ScrollView
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner

/** The restore screen draws edge to edge: it keeps its content clear of the system bars and the keyboard. */
@RunWith(RobolectricTestRunner::class)
class RestoreScreenTest {
    private fun screen(): View {
        val intent = Intent(ApplicationProvider.getApplicationContext(), RestoreActivity::class.java)
            .putExtra(Restore.EXTRA_ARCHIVE, "/nonexistent")
        val activity = Robolectric.buildActivity(RestoreActivity::class.java, intent).setup().get()
        return activity.findViewById<ViewGroup>(android.R.id.content).getChildAt(0)
    }

    private fun <T : View> find(v: View, type: Class<T>): T? =
        if (type.isInstance(v)) type.cast(v)
        else (v as? ViewGroup)?.let { g -> (0 until g.childCount).firstNotNullOfOrNull { find(g.getChildAt(it), type) } }

    private fun dispatch(root: View, ime: Int) {
        val insets = WindowInsetsCompat.Builder()
            .setInsets(WindowInsetsCompat.Type.systemBars(), Insets.of(0, 100, 0, 50))
            .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, ime))
            .build()
        ViewCompat.dispatchApplyWindowInsets(root, insets)
    }

    @Test
    fun keepsClearOfTheSystemBars() {
        val root = screen()
        dispatch(root, ime = 0)
        assertEquals(100, root.paddingTop)
        assertEquals(50, root.paddingBottom)
    }

    @Test
    fun keepsClearOfTheKeyboard() {
        val root = screen()
        dispatch(root, ime = 800)
        assertEquals(800, root.paddingBottom)
    }

    @Test
    fun scrollsSoTheFocusedFieldStaysReachable() {
        val root = screen()
        val scroll = find(root, ScrollView::class.java)
        assertTrue(scroll != null && find(scroll, EditText::class.java) != null)
    }
}
