import 'dart:async';

import '../host.dart';

/// The overlay shield (W3 C3, Decision 15, amended by F30): while a trusted card shows, or a
/// Settings page that grants or raises something is open (the MCP server page, Budgets,
/// Permissions), the host drops touches that pass through another app's window
/// (`filterTouchesWhenObscured`) and hides other apps' overlays (`setHideOverlayWindows`).
///
/// Reference-counted per [Host]: the first [acquire] turns it on and the last [release] turns
/// it off, so two cards on screen keep it on until both are gone. A card holds it while it is
/// on stage (`ArmedButtons.shieldHost`: its tab shows, its route is current); a granting
/// Settings page from `initState` to `dispose` (it is a pushed route of its own). A host failure is ignored: the card still works,
/// it is only unshielded.
class CardShield {
  CardShield._();

  static final _held = <Host, int>{};

  static void acquire(Host host) {
    final n = _held[host] ?? 0;
    _held[host] = n + 1;
    if (n == 0) _set(host, true);
  }

  static void release(Host host) {
    final n = _held[host] ?? 0;
    assert(n > 0, 'CardShield.release without acquire');
    if (n <= 1) {
      _held.remove(host);
      if (n == 1) _set(host, false);
    } else {
      _held[host] = n - 1;
    }
  }

  static void _set(Host host, bool on) =>
      unawaited(host.setCardShield(on).catchError((Object _) {}));
}
