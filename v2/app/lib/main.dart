import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';

import 'core/cities.dart';
import 'core/core_client.dart';
import 'core/device_location.dart';
import 'core/geoip.dart';
import 'core/transport.dart';
import 'core/window_host.dart';
import 'core/windows_toast.dart';
import 'l10n/generated/app_localizations.dart';
import 'state/app_info.dart';
import 'state/home_controller.dart';
import 'state/os_toasts.dart';
import 'state/service_view.dart';
import 'state/ui_prefs.dart';
import 'sync/sync_client.dart';
import 'sync/sync_session.dart';
import 'theme/theme.dart';
import 'ui/common/ambient.dart';
import 'ui/common/toast_host.dart';
import 'ui/shell/window_shell.dart';
import 'ui/common/phone_layout.dart';
import 'ui/home/home_screen.dart';
import 'ui/mobile/home_mobile_screen.dart';
import 'ui/mobile/split_mobile_screen.dart';
import 'ui/mobile/telemetry_mobile_screen.dart';
import 'ui/mobile/settings_mobile_screen.dart';
import 'ui/mobile/servers_mobile_screen.dart';
import 'ui/servers/servers_screen.dart';
import 'ui/service/service_screen.dart';
import 'ui/splash/splash_screen.dart';
import 'ui/settings/settings_screen.dart';
import 'ui/setup/setup_screen.dart';
import 'ui/split/split_screen.dart';
import 'ui/telemetry/telemetry_screen.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  unawaited(GeoIp.load()); // only needed once the user adds a server
  final prefs = Platform.isAndroid ? await FileUiPrefsStore.androidDefault() : FileUiPrefsStore.windowsDefault();
  // The sync pairing is remembered in a file beside the one for the looks.
  final syncStore = prefs == null ? null : FileSyncSessionStore.besides(prefs.path);
  final controller = HomeController(uiPrefs: prefs, syncController: SyncController(sessionStore: syncStore));
  // The saved theme and language are in place before the first frame.
  await controller.loadUiPrefs();
  await controller.sync.restore();
  if (Platform.isWindows) {
    // "Detect city": the position is read once, matched offline and dropped.
    unawaited(CityTable.load().then((_) => controller.useLocationReader(readWindowsLocation)));
  }
  // The splash is the Windows window's. Android has its system splash.
  runApp(CharonApp(
    controller: controller,
    showSplash: Platform.isWindows,
    // The frameless window and the tray are the Windows runner's.
    windowHost: Platform.isWindows ? NativeWindowHost() : null,
    osToasts: Platform.isWindows ? OsToasts(toaster: WindowsToaster()) : null,
  ));

  // The supervisor opens the pipe now, and again every few seconds while the
  // service is away, so the window comes back by itself when the service does.
  if (Platform.isWindows) {
    controller.service.setConnector(() => _connectWindows(controller));
    unawaited(controller.service.reconnect());
  } else if (Platform.isAndroid) {
    controller.service.setConnector(() => _connectAndroid(controller));
    unawaited(controller.service.reconnect());
  }
}

/// Opens the service pipe and hands its client to the controller. Throws
/// [ProtocolMismatch] when no version is shared, anything else when the pipe
/// cannot be opened.
Future<void> _connectWindows(HomeController controller) async {
  const pipe = String.fromEnvironment('CHARON_PIPE', defaultValue: r'\\.\pipe\charon');
  final transport = await IpcTransport.connect(pipe);
  final client = CoreClient(transport);
  try {
    final ack = await client.hello(appVersion: appVersion);
    controller.attachClient(client,
        initialStatus: ack.status, serviceVersion: ack.serviceVersion, xrayVersion: ack.xrayVersion);
  } catch (_) {
    unawaited(transport.close());
    rethrow;
  }
}

Future<void> _connectAndroid(HomeController controller) async {
  final transport = PlatformChannelTransport();
  final client = CoreClient(transport);
  final ack = await client.hello(appVersion: appVersion);
  controller.attachClient(
    client,
    initialStatus: ack.status,
    serviceVersion: ack.serviceVersion,
    xrayVersion: ack.xrayVersion,
    platformTransport: transport,
  );
}

class CharonApp extends StatefulWidget {
  const CharonApp({
    super.key,
    required this.controller,
    this.locale,
    this.themeData,
    this.showSplash = false,
    this.windowHost,
    this.osToasts,
  });

  final HomeController controller;
  final Locale? locale;
  final ThemeData? themeData;

  /// Draws the splash over the first screen until the service has been tried.
  final bool showSplash;

  /// The frameless window and the tray. Without one, the title bar buttons and
  /// the tray do nothing (Android, tests).
  final WindowHost? windowHost;

  /// The toasts of Windows (see [OsToasts]).
  final OsToasts? osToasts;

  @override
  State<CharonApp> createState() => _CharonAppState();
}

class _CharonAppState extends State<CharonApp> {
  var _splashDone = false;
  final _splashKey = GlobalKey();
  final _navigatorKey = GlobalKey<NavigatorState>();
  late var _tabTaps = widget.controller.tabTaps;

  HomeController get controller => widget.controller;

  @override
  void initState() {
    super.initState();
    controller.addListener(_closePagesOnTab);
  }

  @override
  void dispose() {
    controller.removeListener(_closePagesOnTab);
    super.dispose();
  }

  /// The sidebar changes the tab under the page that is on top, and a page opened over a tab
  /// (Updates, Licences, Privacy, Diagnostics are pushed routes) kept covering it: the window
  /// seemed to ignore the sidebar. A press of any tab closes every page on top.
  void _closePagesOnTab() {
    if (controller.tabTaps == _tabTaps) return;
    _tabTaps = controller.tabTaps;
    _navigatorKey.currentState?.popUntil((route) => route.isFirst);
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: controller,
      builder: (context, _) {
        final activeTab = controller.activeTabIndex;
        Widget screen;
        if (controller.isFirstRun) {
          screen = SetupScreen(controller: controller);
        } else if (controller.service.view != null) {
          screen = ServiceScreen(controller: controller);
        } else if (activeTab == 1) {
          screen = Builder(
            builder: (context) => isPhoneLayout(context)
                ? ServersMobileScreen(controller: controller)
                : ServersScreen(controller: controller),
          );
        } else if (activeTab == 2) {
          screen = Builder(
            builder: (context) =>
                isPhoneLayout(context) ? SplitMobileScreen(controller: controller) : SplitScreen(controller: controller),
          );
        } else if (activeTab == 3) {
          screen = Builder(
            builder: (context) =>
                isPhoneLayout(context) ? TelemetryMobileScreen(controller: controller) : TelemetryScreen(controller: controller),
          );
        } else if (activeTab == 4) {
          screen = Builder(
            builder: (context) =>
                isPhoneLayout(context) ? SettingsMobileScreen(controller: controller) : SettingsScreen(controller: controller),
          );
        } else {
          // A phone gets the phone Home (HomeMobile board). The other places still have only
          // their desktop layout, until their phone boards are built.
          screen = Builder(
            builder: (context) =>
                isPhoneLayout(context) ? HomeMobileScreen(controller: controller) : HomeScreen(controller: controller),
          );
        }

        ThemeData activeTheme = widget.themeData ?? CharonTheme.dark;
        if (widget.themeData == null) {
          if (controller.themeMode == ThemeMode.light) {
            activeTheme = CharonTheme.light;
          } else if (controller.themeMode == ThemeMode.dark) {
            activeTheme = CharonTheme.dark;
          }
        }

        return MaterialApp(
          title: 'Charon',
          debugShowCheckedModeBanner: false,
          theme: activeTheme,
          // Every color tweens to the other theme in 420 ms (board 01b Light mode).
          themeAnimationDuration: CharonDurations.of(context, CharonDurations.theme),
          themeAnimationCurve: CharonCurves.standard,
          locale: widget.locale ?? controller.locale,
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          // The window light behind every page, under the glass of the cards.
          navigatorKey: _navigatorKey,
          builder: (context, child) {
            // Words that differ between a PC and a phone follow the layout.
            controller.phoneLayout = isPhoneLayout(context);
            return WindowShell(
              host: widget.windowHost ?? const NoWindowHost(),
              controller: controller,
              navigatorKey: _navigatorKey,
              toasts: widget.osToasts,
              child: PageBackdrop(
                home: !controller.isFirstRun && controller.service.view == null && activeTab == 0,
                // The toast sits above every screen and dialog, in the one window.
                child: Stack(children: [child!, ToastHost(controller: controller)]),
              ),
            );
          },
          // The splash goes inside the home, not around the app: it needs the Overlay of the
          // Navigator (the window buttons have tooltips). Keyed, so it keeps its clock when the
          // screen under it changes.
          home: widget.showSplash && !_splashDone
              ? Stack(
                  children: [
                    screen,
                    Positioned.fill(
                      child: SplashScreen(
                        key: _splashKey,
                        controller: controller,
                        onDone: () => setState(() => _splashDone = true),
                        onQuit: () => exit(0),
                      ),
                    ),
                  ],
                )
              : screen,
        );
      },
    );
  }
}
