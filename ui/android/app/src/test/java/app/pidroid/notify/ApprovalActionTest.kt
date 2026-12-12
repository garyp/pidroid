package app.pidroid.notify

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Every notification action's answer to the core: the shade's Allow once, Allow site for 1 hour and
 * Deny each reach `Native.answerApproval(id, allow, scope)` with exactly these values. The device
 * journey `approval_from_notification` taps only one of them; this is the permission gate for the rest.
 */
class ApprovalActionTest {
    @Test
    fun allowOnceAllowsWithScopeOnce() {
        val a = ApprovalAction.of(allow = true, site = false)
        assertEquals(ApprovalAction.ALLOW_ONCE, a)
        assertTrue(a.allow)
        assertEquals("once", a.scope)
        assertEquals("Allow once", a.title)
    }

    @Test
    fun allowSiteAllowsWithSiteScopeForOneHour() {
        val a = ApprovalAction.of(allow = true, site = true)
        assertEquals(ApprovalAction.ALLOW_SITE, a)
        assertTrue(a.allow)
        assertEquals("site-1h", a.scope)
        assertEquals("Allow site for 1 hour", a.title)
    }

    @Test
    fun denyDeniesWithScopeOnce() {
        val a = ApprovalAction.of(allow = false, site = false)
        assertEquals(ApprovalAction.DENY, a)
        assertFalse(a.allow)
        assertEquals("once", a.scope)
        assertEquals("Deny", a.title)
    }

    @Test
    fun denyNeverGrantsTheSite() {
        val a = ApprovalAction.of(allow = false, site = true)
        assertEquals(ApprovalAction.DENY, a)
        assertFalse(a.allow)
        assertEquals("once", a.scope)
        assertEquals("once", ApprovalReceiver.scope(allow = false, site = true))
    }

    @Test
    fun receiverScopeMatchesEveryAction() {
        for (a in ApprovalAction.values()) {
            assertEquals(a.name, a.scope, ApprovalReceiver.scope(a.allow, a.site))
            assertEquals(a.name, a, ApprovalAction.of(a.allow, a.site))
        }
    }

    @Test
    fun theThreeActionsAreDistinct() {
        assertEquals(3, ApprovalAction.values().map { Triple(it.allow, it.site, it.scope) }.toSet().size)
        assertEquals(3, ApprovalAction.values().map { it.title }.toSet().size)
    }
}
