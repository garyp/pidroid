import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';

/// The centre of [text] where it is rendered, in selectable text (a [RenderEditable]) or
/// plain text (a [RenderParagraph]).
Offset textCentre(WidgetTester tester, String text) {
  Offset? found;
  void visit(RenderObject object) {
    if (found != null) return;
    final (plain, boxes) = switch (object) {
      RenderEditable() => (object.plainText, object.getBoxesForSelection),
      RenderParagraph() => (
        object.text.toPlainText(),
        object.getBoxesForSelection,
      ),
      _ => (null, null),
    };
    final at = plain?.indexOf(text) ?? -1;
    if (at >= 0) {
      final box = boxes!(
        TextSelection(baseOffset: at, extentOffset: at + text.length),
      ).first.toRect();
      found = (object as RenderBox).localToGlobal(box.center);
      return;
    }
    object.visitChildren(visit);
  }

  visit(tester.binding.renderViews.first);
  return found ?? (throw StateError('"$text" is not on screen'));
}
