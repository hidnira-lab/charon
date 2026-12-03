import 'package:charon/gen/charon/v1/charon.pb.dart';
import 'package:charon/main.dart';
import 'package:charon/state/home_controller.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fonts.dart';

// A real click test found it: on the Updates page the sidebar buttons did nothing. Updates is a
// page pushed over the Settings tab, and a tab press changed the tab under it without closing it.
void main() {
  setUpAll(loadAppFonts);

  Future<HomeController> open(WidgetTester tester) async {
    tester.view.physicalSize = const Size(1024, 768);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    final controller = HomeController(
      initialStatus: Status(phase: Phase.PHASE_IDLE),
      initialConfig: Config(servers: [Server(id: 'SRV-01', displayName: 'Home VPS')]),
    );
    await tester.pumpWidget(CharonApp(controller: controller));
    await tester.pumpAndSettle();
    return controller;
  }

  Future<void> pushPage(WidgetTester tester) async {
    tester.state<NavigatorState>(find.byType(Navigator).first).push(
          MaterialPageRoute<void>(builder: (_) => const Scaffold(body: Center(child: Text('a page on top')))),
        );
    await tester.pumpAndSettle();
    expect(find.text('a page on top'), findsOneWidget);
  }

  testWidgets('pressing another tab closes the page that covers the tabs', (tester) async {
    final controller = await open(tester);
    controller.setTab(4);
    await tester.pumpAndSettle();
    await pushPage(tester);

    controller.setTab(1);
    await tester.pumpAndSettle();

    expect(find.text('a page on top'), findsNothing);
    expect(controller.activeTabIndex, 1);
  });

  testWidgets('pressing the tab that is already open also closes the page on top', (tester) async {
    final controller = await open(tester);
    controller.setTab(4);
    await tester.pumpAndSettle();
    await pushPage(tester);

    controller.setTab(4);
    await tester.pumpAndSettle();

    expect(find.text('a page on top'), findsNothing);
  });

  testWidgets('without a page on top a tab press changes nothing else', (tester) async {
    final controller = await open(tester);
    controller.setTab(2);
    await tester.pumpAndSettle();
    expect(controller.activeTabIndex, 2);
    expect(tester.takeException(), isNull);
  });
}
