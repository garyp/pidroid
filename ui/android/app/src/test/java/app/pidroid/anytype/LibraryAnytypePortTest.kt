package app.pidroid.anytype

import io.anytype.apibridge.client.BridgeException
import org.junit.Assert.assertEquals
import org.junit.Test

/** [LibraryAnytypePort.codeOf]: the library's exceptions are plain Kotlin classes (preflight F2). */
class LibraryAnytypePortTest {
    @Test
    fun code_of_each_bridge_exception() {
        assertEquals(5, LibraryAnytypePort.codeOf(BridgeException.ApprovalRequired()))
        assertEquals(100, LibraryAnytypePort.codeOf(BridgeException.NotInstalled("io.anytype.app")))
        assertEquals(101, LibraryAnytypePort.codeOf(BridgeException.Untrusted("io.anytype.app")))
        for (code in 1..4) {
            assertEquals(code, LibraryAnytypePort.codeOf(BridgeException.Failed(code, "detail")))
        }
        // An unknown code passes through; Rust names it `code <n>`.
        assertEquals(42, LibraryAnytypePort.codeOf(BridgeException.Failed(42, "detail")))
        // 0 is success, never a failure's code.
        assertEquals(4, LibraryAnytypePort.codeOf(BridgeException.Failed(0, "detail")))
    }
}
