package app.pidroid.signin

import android.app.Activity
import android.os.Bundle

/**
 * Handles `pidroid://sign-in-done` (the success page's "Return to PiDroid" link): brings the
 * app back to the front and finishes. It has no UI and reads nothing from the incoming intent
 * ([SignInReturn.intent] takes none).
 */
class SignInReturnActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        startActivity(SignInReturn.intent(this))
        finish()
    }
}
