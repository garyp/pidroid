// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:material_ui/material_ui.dart';

/// PiDroid's theme, for the app and the restore screen.
ThemeData pidroidTheme(Brightness brightness) =>
    ThemeData(colorSchemeSeed: Colors.indigo, brightness: brightness);
