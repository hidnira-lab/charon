import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:fixnum/fixnum.dart';
import 'package:flutter/material.dart';

import '../core/cities.dart';
import '../core/core_client.dart';
import '../core/device_location.dart';
import '../core/elevated.dart';
import '../core/transport.dart';
import '../core/update_bundle.dart';
import '../gen/charon/v1/charon.pb.dart';
import '../sync/sync_client.dart';
import 'app_info.dart';
import 'dns_input.dart';
import 'installed_apps.dart';
import 'location_status.dart';
import 'service_supervisor.dart';
import 'staged_installer.dart';
import 'toast.dart';
import 'ui_prefs.dart';
import 'throughput_history.dart';
import 'ui_state.dart';

export 'service_supervisor.dart' show InstallMode, Recovery, ServiceStatus;

/// One change of the tunnel phase, as the service clock saw it.
typedef StateChange = ({int atMs, Phase from, Phase to});

enum DnsMode { tunnelDefault, custom }

/// State controller for the Home screen, connecting to [CoreClient] events
/// and projecting the active state with [projectState].
class HomeController extends ChangeNotifier {
  HomeController({
    CoreClient? client,
    PlatformChannelTransport? platformTransport,
    Status? initialStatus,
    Config? initialConfig,
    bool? hasServers,
    this._isFirstRun = false,
    this._themeMode = ThemeMode.system,
    this._locale,
    SyncController? syncController,
    ServiceSupervisor? serviceSupervisor,
    int Function()? clock,
    UiPrefsStore? uiPrefs,
    ProcessRunner? runAdmin,
    String? stagingDir,
    String? serviceVersion,
    InstalledApps? installedApps,
  })  : installedApps = installedApps ?? ChannelInstalledApps(),
        _runAdmin = runAdmin ?? runElevated,
        _stagingDir = stagingDir ?? defaultStagingDir,
        _serviceVersion = serviceVersion ?? '',
        _clock = clock ?? (() => DateTime.now().millisecondsSinceEpoch),
        _status = initialStatus ?? Status(),
        _config = initialConfig,
        _hasServers = hasServers ?? (initialConfig?.servers.isNotEmpty ?? true),
        _sync = syncController ?? SyncController(),
        service = serviceSupervisor ?? ServiceSupervisor(),
        _uiStore = uiPrefs {
    _platformTransport = platformTransport;
    unawaited(refreshSystemLockdown());
    _dnsFromConfig();
    _lastPhase = _status.phase;
    _syncAndroidAnomaly(_status);
    _sync.addListener(_onSyncChanged);
    service.addListener(_onSyncChanged);
    _client = client;
    if (_client != null) {
      _initClient();
    }
  }

  CoreClient? _client;
  PlatformChannelTransport? _platformTransport;

  /// The apps of the phone, for the split tunnel picker (Android only, never asked on a PC).
  final InstalledApps installedApps;

  // Time. Every time shown on screen is derived from the core's Status
  // (phase_since_ms, next_try_at_ms), which uses the service clock. The offset
  // between that clock and this one is taken from each snapshot.
  final int Function() _clock;
  int _serviceClockOffsetMs = 0;

  /// The service clock right now, in milliseconds.
  int get serviceNowMs => _clock() + _serviceClockOffsetMs;

  /// How long the current phase has lasted, or null when the core has not said
  /// when it began.
  Duration? get phaseElapsed {
    final since = _status.phaseSinceMs.toInt();
    if (since <= 0) return null;
    return Duration(milliseconds: (serviceNowMs - since).clamp(0, 1 << 52).toInt());
  }

  /// Whole seconds until the next retry, or null when none is scheduled.
  int? get secondsToNextTry {
    final at = _status.nextTryAtMs.toInt();
    if (at <= 0) return null;
    final left = at - serviceNowMs;
    return left <= 0 ? 0 : (left / 1000).ceil();
  }

  final SyncController _sync;

  /// The Charon service: whether it answers, and starting, repairing and updating it.
  final ServiceSupervisor service;
  Status _status;
  Config? _config;
  Throughput? _throughput;
  Quota? _quota;

  /// The last five minutes of throughput for the Telemetry chart. Cleared when
  /// the session ends, so an old line never looks live.
  final ThroughputHistory throughputHistory = ThroughputHistory();
  bool _hasServers;
  bool _isFirstRun;
  int _activeTabIndex = 0;
  StreamSubscription<Event>? _eventSub;

  final _notices = StreamController<Notice>.broadcast();

  /// What the service tells without being asked (a reconnect, a move to the
  /// backup, held traffic, a quota level). The window shows these as toasts.
  Stream<Notice> get notices => _notices.stream;
  bool _isDisposed = false;

  void _onSyncChanged() {
    if (!_isDisposed) {
      notifyListeners();
    }
  }

  SyncController get sync => _sync;

  // Telemetry in-memory buffer (2000 lines max per source)
  static const int maxLogLines = 2000;
  final List<LogLine> _xrayLogs = [];
  final List<LogLine> _coreLogs = [];
  int _xrayDroppedCount = 0;
  int _coreDroppedCount = 0;

  // Updates state (05b Updates)
  UpdateState _coreUpdateState = UpdateState(
    kind: UpdateKind.UPDATE_KIND_CORE,
  );

  UpdateState _appUpdateState = UpdateState(
    kind: UpdateKind.UPDATE_KIND_APP,
  );

  bool _isFileUploading = false;
  int _fileUploadProgress = 0;
  String? _fileVerificationResult;

  // Settings & preferences state
  ThemeMode _themeMode = ThemeMode.system;
  Locale? _locale;
  DnsMode _dnsMode = DnsMode.tunnelDefault;
  String _customDns = '';
  bool _launchAtStartup = false;

  // Android specific states (N09 & N10)
  bool _hasVpnPermission = true;
  bool _hasNotificationPermission = true;
  bool _anotherVpnTookOver = false;
  bool _stoppedByAndroid = false;
  String _greetingName = '';
  bool _detectCity = true;
  String _city = '';
  String _countryCode = '';

  CoreClient? get client => _client;
  Status get status => _status;
  Config? get config => _config;
  Throughput? get throughput => _throughput;
  Quota? get quota => _quota;
  bool get hasServers => _hasServers;
  bool get isFirstRun => _isFirstRun;
  int get activeTabIndex => _activeTabIndex;

  void setIsFirstRun(bool value) {
    _isFirstRun = value;
    if (!value) _setupEnded();
    notifyListeners();
  }

  Future<void> completeFirstRun({
    Server? server,
    bool? killSwitch,
    bool? allowLocalNetwork,
    bool? launchAtStartup,
    bool keepSetupOpen = false,
  }) async {
    if (server != null) {
      final exists = _config?.servers.any((s) => s.id == server.id) ?? false;
      if (!exists) {
        await addServer(server);
      }
    }
    if (killSwitch != null) {
      await setKillSwitch(killSwitch);
    }
    if (allowLocalNetwork != null) {
      await setAllowLocalNetwork(allowLocalNetwork);
    }
    if (launchAtStartup != null) {
      setLaunchAtStartup(launchAtStartup);
    }
    if (keepSetupOpen) {
      // The setup applies the choices before the first connect and finishes after it.
      notifyListeners();
      return;
    }
    _isFirstRun = false;
    _setupEnded();
    _activeTabIndex = 0;
    notifyListeners();
  }

  List<LogLine> get xrayLogs => List.unmodifiable(_xrayLogs);
  List<LogLine> get coreLogs => List.unmodifiable(_coreLogs);
  int get xrayDroppedCount => _xrayDroppedCount;
  int get coreDroppedCount => _coreDroppedCount;

  UpdateState get coreUpdateState => _coreUpdateState;
  UpdateState get appUpdateState => _appUpdateState;
  bool get isFileUploading => _isFileUploading;
  int get fileUploadProgress => _fileUploadProgress;
  String? get fileVerificationResult => _fileVerificationResult;

  void setCoreUpdateState(UpdateState state) {
    _coreUpdateState = state;
    notifyListeners();
  }

  void setAppUpdateState(UpdateState state) {
    _appUpdateState = state;
    notifyListeners();
  }

  void _logError(Object error) => debugPrint('HomeController: $error');

  bool _isCheckingUpdates = false;

  /// Starts a program with administrator rights (the UAC prompt) and returns its exit code.
  final ProcessRunner _runAdmin;
  final String _stagingDir;
  bool _installingApp = false;

  /// True while a "Check now" is waiting for the service to answer.
  bool get isCheckingUpdates => _isCheckingUpdates;

  Future<void> checkUpdates() async {
    if (_isCheckingUpdates) return;
    _isCheckingUpdates = true;
    notifyListeners();
    try {
      if (_client != null) await _client!.checkUpdate();
    } catch (e) {
      _logError(e);
    } finally {
      _isCheckingUpdates = false;
      notifyListeners();
    }
  }

  /// Installs the staged Charon app update. The service verified the installer and
  /// staged it; it cannot show a UAC prompt (it runs as LocalSystem), so the window
  /// starts the installer itself, with the prompt, and only what the service answered
  /// to this command: a path that is not directly inside the staging folder is never
  /// started. The window cannot hand the service a path to run, it only receives one.
  /// A file update that was verified ends up here too.
  Future<void> applyAppUpdate() async {
    final client = _client;
    if (client == null || _installingApp) return;
    _installingApp = true;
    try {
      final r = await client.applyUpdate(UpdateKind.UPDATE_KIND_APP, ApplyWhen.APPLY_NOW);
      if (r.hasError()) {
        _logError('applyUpdate refused: ${r.error.code.name}');
        return;
      }
      final st = r.hasUpdateState() ? r.updateState : _appUpdateState;
      if (st.stage != UpdateStage.UPDATE_APPLYING || st.stagedInstaller.isEmpty) return;
      await _startInstaller(st);
    } catch (e) {
      _logError(e);
    } finally {
      _installingApp = false;
    }
  }

  Future<void> _startInstaller(UpdateState st) async {
    final path = st.stagedInstaller;
    if (!isStagedInstaller(path, _stagingDir)) {
      _logError('the staged installer is not in the staging folder, not started');
      _setAppStage(st, UpdateStage.UPDATE_CANNOT_CHECK, failureKey: 'error.update.failed');
      return;
    }
    // /SILENT: the installer shows its progress and asks nothing but the UAC prompt.
    final code = await _runAdmin(path, const ['/SILENT']);
    if (code == elevationDeclined) {
      // The person said No: back to "ready", so Install is there again, with no error.
      _setAppStage(st, UpdateStage.UPDATE_READY);
    } else if (code == 0) {
      _setAppStage(st, UpdateStage.UPDATE_UPDATED);
    } else {
      _setAppStage(st, UpdateStage.UPDATE_CANNOT_CHECK, failureKey: 'error.update.failed');
    }
  }

  void _setAppStage(UpdateState from, UpdateStage stage, {String failureKey = ''}) {
    _appUpdateState = from.deepCopy()
      ..stage = stage
      ..failureKey = failureKey;
    notifyListeners();
  }

  Future<void> applyCoreUpdate({required ApplyWhen when}) async {
    if (when == ApplyWhen.APPLY_WHEN_DISCONNECTED) {
      _coreUpdateState.stage = UpdateStage.UPDATE_QUEUED;
    } else {
      _coreUpdateState.stage = UpdateStage.UPDATE_APPLYING;
    }
    notifyListeners();

    if (_client != null) {
      try {
        await _client!.applyUpdate(UpdateKind.UPDATE_KIND_CORE, when);
      } catch (e) {
        _logError(e);
      }
    }
  }

  Future<void> rollbackCore() async {
    if (_client != null) {
      try {
        await _client!.rollbackCore();
      } catch (e) {
        _logError(e);
      }
    }
  }

  void resetFileUpload() {
    _isFileUploading = false;
    _fileUploadProgress = 0;
    _fileVerificationResult = null;
    notifyListeners();
  }

  /// Sends a `.charonup` file the user chose to the service, which checks the
  /// signature and everything else. A file that is too big, cannot be read or is
  /// not a bundle never leaves the window: the card says it is not valid.
  Future<bool> updateFromFile(File file) async {
    UpdateKind? kind;
    Uint8List? bytes;
    try {
      if (await file.length() <= maxUpdateFileBytes) {
        bytes = await file.readAsBytes();
        kind = updateKindOfBundle(bytes);
      }
    } on FileSystemException {
      // Falls through to the same answer: nothing was installed.
    }
    if (kind != null && bytes != null) return uploadUpdateFileBytes(kind, bytes);
    _isFileUploading = false;
    _fileVerificationResult = 'failed';
    notifyListeners();
    return false;
  }

  /// Streams a manual update bundle or binary ([bytes]) to the service in
  /// chunks via `UpdateFileChunk` and records verification status.
  Future<bool> uploadUpdateFileBytes(
    UpdateKind kind,
    List<int> bytes, {
    int chunkSize = 256 * 1024,
  }) async {
    if (_client == null || bytes.isEmpty) {
      _fileVerificationResult = 'failed';
      notifyListeners();
      return false;
    }

    _isFileUploading = true;
    _fileUploadProgress = 0;
    _fileVerificationResult = null;
    notifyListeners();

    try {
      var offset = 0;
      Response? lastResp;
      while (offset < bytes.length) {
        final end = (offset + chunkSize < bytes.length)
            ? offset + chunkSize
            : bytes.length;
        final isLast = end == bytes.length;
        lastResp = await _client!.updateFileChunk(
          UpdateFileChunk(
            kind: kind,
            offset: Int64(offset),
            data: bytes.sublist(offset, end),
            last: isLast,
          ),
        );
        offset = end;
        _fileUploadProgress = ((offset * 100) ~/ bytes.length).clamp(0, 100);
        notifyListeners();
        if (lastResp.hasError()) {
          _isFileUploading = false;
          _fileVerificationResult = 'failed';
          notifyListeners();
          return false;
        }
      }

      if (lastResp != null && lastResp.hasUpdateState()) {
        if (kind == UpdateKind.UPDATE_KIND_CORE) {
          _coreUpdateState = lastResp.updateState;
        } else {
          _appUpdateState = lastResp.updateState;
        }
      }
      _isFileUploading = false;
      _fileVerificationResult = 'verified';
      notifyListeners();
      return true;
    } catch (_) {
      _isFileUploading = false;
      _fileVerificationResult = 'failed';
      notifyListeners();
      return false;
    }
  }

  ThemeMode get themeMode => _themeMode;
  Locale? get locale => _locale;
  DnsMode get dnsMode => _dnsMode;
  String get customDns => _customDns;
  bool get launchAtStartup => _launchAtStartup;
  ServiceStatus get serviceStatus => service.status;
  bool get isServiceRestarting => service.isRestarting;
  bool get hasVpnPermission => _hasVpnPermission;
  bool get hasNotificationPermission => _hasNotificationPermission;
  bool get anotherVpnTookOver => _anotherVpnTookOver;
  bool get stoppedByAndroid => _stoppedByAndroid;

  /// Android's Always-on VPN and "Block connections without VPN" for Charon.
  /// With lockdown on, Android blocks all internet while Charon is not
  /// connected, so Home must not say traffic goes direct.
  bool get systemAlwaysOn => _systemAlwaysOn;

  /// The app is laid out for a phone (the `*Mobile` boards). Set by the app on every build,
  /// so words that differ between a PC and a phone ("this PC", "this phone") can follow it.
  bool phoneLayout = false;
  bool get systemLockdown => _systemLockdown;
  bool _systemAlwaysOn = false;
  bool _systemLockdown = false;

  void setSystemLockdown({required bool alwaysOn, required bool lockdown}) {
    if (_systemAlwaysOn == alwaysOn && _systemLockdown == lockdown) return;
    _systemAlwaysOn = alwaysOn;
    _systemLockdown = lockdown;
    notifyListeners();
  }

  /// Asks Android again. Runs at start and on every phase change, which is when
  /// the system has just rebound the service after the user changed a switch.
  Future<void> refreshSystemLockdown() async {
    final t = _platformTransport;
    if (t == null) return;
    try {
      final f = await t.vpnLockdown();
      if (!_isDisposed) setSystemLockdown(alwaysOn: f.alwaysOn, lockdown: f.lockdown);
    } catch (_) {
      // Keep the last known answer.
    }
  }

  void setQuota(Quota quota) {
    _quota = quota;
    notifyListeners();
  }

  void setStatus(Status status) {
    _status = status;
    _syncAndroidAnomaly(status);
    _onStatus(status);
    notifyListeners();
  }

  /// The last 500 phase changes, oldest first, for the diagnostics export.
  static const maxStateChanges = 500;
  final List<StateChange> _stateChanges = [];
  Phase? _lastPhase;

  List<StateChange> get stateChanges => List.unmodifiable(_stateChanges);

  void _onStatus(Status status) {
    if (status.phase == Phase.PHASE_IDLE) throughputHistory.clear();
    final from = _lastPhase;
    // PHASE_UNSPECIFIED is "nothing said yet", not a state the tunnel was in.
    if (from != null && from != Phase.PHASE_UNSPECIFIED && from != status.phase) {
      unawaited(refreshSystemLockdown());
      _stateChanges.add((atMs: serviceNowMs, from: from, to: status.phase));
      if (_stateChanges.length > maxStateChanges) _stateChanges.removeAt(0);
    }
    _lastPhase = status.phase;
  }

  void _recordThroughput(Throughput t) {
    _throughput = t;
    throughputHistory.add(t.downBps.toInt() / 1e6, t.upBps.toInt() / 1e6);
  }

  void _syncAndroidAnomaly(Status status) {
    if (status.serviceNowMs != 0) {
      _serviceClockOffsetMs = status.serviceNowMs.toInt() - _clock();
    }
    final anomaly = projectAndroidAnomaly(status);
    switch (anomaly) {
      case AndroidSessionAnomaly.vpnRevoked:
        _hasVpnPermission = false;
        _anotherVpnTookOver = false;
        _stoppedByAndroid = false;
      case AndroidSessionAnomaly.anotherVpn:
        _hasVpnPermission = true;
        _anotherVpnTookOver = true;
        _stoppedByAndroid = false;
      case AndroidSessionAnomaly.androidStopped:
        _hasVpnPermission = true;
        _anotherVpnTookOver = false;
        _stoppedByAndroid = true;
      case AndroidSessionAnomaly.none:
        if (status.phase != Phase.PHASE_IDLE) {
          _hasVpnPermission = true;
          _anotherVpnTookOver = false;
          _stoppedByAndroid = false;
        }
    }
  }

  void setServiceStatus(ServiceStatus status) => service.setStatus(status);

  void setHasVpnPermission(bool value) {
    _hasVpnPermission = value;
    notifyListeners();
  }

  void setHasNotificationPermission(bool value) {
    _hasNotificationPermission = value;
    notifyListeners();
  }

  void setAnotherVpnTookOver(bool value) {
    _anotherVpnTookOver = value;
    notifyListeners();
  }

  void setStoppedByAndroid(bool value) {
    _stoppedByAndroid = value;
    notifyListeners();
  }

  Future<void> restartService() => service.restart();

  String get greetingName => _greetingName;
  bool get detectCity => _detectCity;
  String get city => _city;
  String get countryCode => _countryCode;

  bool _hasPendingSplitChanges = false;
  final Set<String> _pendingSplitRules = {};

  bool get hasPendingSplitChanges =>
      _hasPendingSplitChanges && (_status.phase == Phase.PHASE_UP || _status.phase == Phase.PHASE_VERIFYING);

  bool isRulePending(String value) =>
      _hasPendingSplitChanges && _pendingSplitRules.contains(value);

  SplitMode get splitMode {
    if (_config?.hasSplit() == true && _config!.split.mode != SplitMode.SPLIT_UNSPECIFIED) {
      return _config!.split.mode;
    }
    return SplitMode.SPLIT_ALL_EXCEPT_LISTED;
  }

  List<Rule> get activeSplitRules {
    if (_config == null || !_config!.hasSplit()) return const [];
    return splitMode == SplitMode.SPLIT_ONLY_LISTED
        ? _config!.split.onlyListed
        : _config!.split.allExceptListed;
  }

  void _bumpConfigVersion() {
    final base = _config!.version > _status.configVersion
        ? _config!.version
        : _status.configVersion;
    _config!.version = base + Int64(1);
  }

  Future<void> setSplitMode(SplitMode mode) async {
    _config ??= Config();
    _config!.ensureSplit().mode = mode;
    _bumpConfigVersion();
    if (_status.phase == Phase.PHASE_UP || _status.phase == Phase.PHASE_VERIFYING) {
      _hasPendingSplitChanges = true;
    }
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<bool> addSplitRule(Rule rule) async => await addSplitRules([rule]) == 1;

  /// Adds the rules that fit under the limit of 1000 in one save. Returns how many were added.
  Future<int> addSplitRules(List<Rule> rules) async {
    _config ??= Config();
    final split = _config!.ensureSplit();
    final list = splitMode == SplitMode.SPLIT_ONLY_LISTED
        ? split.onlyListed
        : split.allExceptListed;
    final room = 1000 - list.length;
    if (room <= 0 || rules.isEmpty) return 0;

    final added = rules.take(room).toList();
    list.addAll(added);
    _bumpConfigVersion();
    if (_status.phase == Phase.PHASE_UP || _status.phase == Phase.PHASE_VERIFYING) {
      _hasPendingSplitChanges = true;
      _pendingSplitRules.addAll([for (final r in added) r.value]);
    }
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
    return added.length;
  }

  Future<void> removeSplitRule(int index) async {
    if (_config == null || !_config!.hasSplit()) return;
    final split = _config!.split;
    final list = splitMode == SplitMode.SPLIT_ONLY_LISTED
        ? split.onlyListed
        : split.allExceptListed;
    if (index < 0 || index >= list.length) return;
    final removed = list.removeAt(index);
    _pendingSplitRules.remove(removed.value);
    _bumpConfigVersion();
    if (_status.phase == Phase.PHASE_UP || _status.phase == Phase.PHASE_VERIFYING) {
      _hasPendingSplitChanges = true;
    }
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  /// Puts [rule] in the place of the one at [index] of the list in use. False when that place is
  /// gone. The pending mark moves to the new rule while the tunnel is up.
  Future<bool> replaceSplitRule(int index, Rule rule) async {
    final list = activeSplitRules;
    if (index < 0 || index >= list.length) return false;
    _pendingSplitRules.remove(list[index].value);
    list[index] = rule;
    await _splitListChanged(pending: [rule.value]);
    return true;
  }

  /// Puts a removed rule back at its place, for Undo.
  Future<void> restoreSplitRule(int index, Rule rule) async {
    if (_config == null || !_config!.hasSplit()) return;
    final list = activeSplitRules;
    list.insert(index.clamp(0, list.length), rule);
    await _splitListChanged(pending: [rule.value]);
  }

  /// What every change to a rule list ends with: a new Config version, the pending mark while
  /// the tunnel is up (rules apply on the next connect), the save, and the redraw.
  Future<void> _splitListChanged({Iterable<String> pending = const []}) async {
    _bumpConfigVersion();
    if (_status.phase == Phase.PHASE_UP || _status.phase == Phase.PHASE_VERIFYING) {
      _hasPendingSplitChanges = true;
      _pendingSplitRules.addAll(pending);
    }
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<void> reconnectForPendingSplit() async {
    _hasPendingSplitChanges = false;
    _pendingSplitRules.clear();
    notifyListeners();
    if (_client != null) {
      try {
        await _client!.disconnect();
        await _client!.connect();
      } catch (e) {
        _logError(e);
      }
    }
  }

  bool get killSwitch => _config?.hasSettings() == true ? _config!.settings.killSwitch : false;
  bool get autoReconnect => _config?.hasSettings() == true ? _config!.settings.autoReconnect : true;
  bool get allowLocalNetwork => _config?.hasSettings() == true ? _config!.settings.allowLocalNetwork : true;

  // Update rules. The proto stores the OFF state, so a Config saved before the
  // fields existed keeps all three rules on.
  bool get updateCheckRule => !(_config?.settings.updateCheckOff ?? false);
  bool get backgroundDownloadRule => !(_config?.settings.backgroundDownloadOff ?? false);
  bool get keepPreviousCoreRule => !(_config?.settings.previousCoreOff ?? false);

  void setThemeMode(ThemeMode mode) {
    if (_themeMode != mode) {
      _themeMode = mode;
      notifyListeners();
      _persistUi();
    }
  }

  void setLocale(Locale? loc) {
    if (_locale != loc) {
      _locale = loc;
      notifyListeners();
      _persistUi();
    }
  }

  // ---- what the window remembers (ui_prefs.dart) ----

  final UiPrefsStore? _uiStore;
  Timer? _uiSaveTimer;

  /// The city and country the user typed or kept. [_city] and [_countryCode]
  /// are what is shown, which is the position of the device while it is
  /// detected. Only the typed ones are saved, so no place found by the device
  /// is ever written to disk.
  String _typedCity = '';
  String _typedCountry = '';

  /// The first run setup was finished or skipped, or a server showed up without it. Only
  /// meaningful once [_prefsLoaded]: without a store (tests) the setup never starts by itself.
  bool _setupDone = false;
  bool _prefsLoaded = false;

  /// The first run starts by itself when nothing says it was done and the service has answered
  /// with no server. It stays on until the setup ends, even though the first server it adds
  /// would end the "no server" on its own. A server found without a setup (an older install)
  /// counts as done, so deleting the last one later does not bring the setup back.
  @override
  void notifyListeners() {
    if (_prefsLoaded && !_setupDone && _config != null && !_isDisposed) {
      if (!_hasServers) {
        _isFirstRun = true;
      } else if (!_isFirstRun) {
        _setupDone = true;
        _persistUi();
      }
    }
    super.notifyListeners();
  }

  void _setupEnded() {
    _setupDone = true;
    _persistUi();
  }

  /// Reads the saved looks and greeting before the first screen is drawn. A
  /// missing or unreadable file leaves the defaults.
  Future<void> loadUiPrefs() async {
    final store = _uiStore;
    if (store == null) return;
    final p = await store.load();
    _setupDone = p.setupDone;
    _prefsLoaded = true;
    _themeMode = ThemeMode.values.firstWhere((m) => m.name == p.theme, orElse: () => ThemeMode.system);
    _locale = syncLanguageToLocale(p.language);
    _greetingName = p.greetingName;
    _detectCity = p.detectCity;
    _typedCity = p.city;
    _typedCountry = p.countryCode;
    _city = _typedCity;
    _countryCode = _typedCountry;
    notifyListeners();
  }

  UiPrefs get _uiPrefsNow => UiPrefs(
        theme: _themeMode.name,
        language: localeToSyncLanguage(_locale),
        greetingName: _greetingName,
        detectCity: _detectCity,
        city: _typedCity,
        countryCode: _typedCountry,
        setupDone: _setupDone,
      );

  /// Saves the prefs. Typing waits a moment ([soon]) so a name is written once,
  /// not once per letter.
  void _persistUi({bool soon = false}) {
    final store = _uiStore;
    if (store == null) return;
    _uiSaveTimer?.cancel();
    if (soon) {
      _uiSaveTimer = Timer(const Duration(milliseconds: 500), () => unawaited(store.save(_uiPrefsNow)));
    } else {
      unawaited(store.save(_uiPrefsNow));
    }
  }

  void setDnsMode(DnsMode mode) {
    if (_dnsMode != mode) {
      _dnsMode = mode;
      notifyListeners();
      unawaited(_saveDns());
    }
  }

  void setCustomDns(String dns) {
    if (_customDns != dns) {
      _customDns = dns;
      notifyListeners();
      unawaited(_saveDns());
    }
  }

  /// Sends the resolver to the service. Only a CUSTOM choice with a usable
  /// address is saved; anything else saves the default (empty), which is the
  /// board's "not saved, Charon keeps the default until this is fixed". The
  /// service uses it from the next connect.
  Future<void> _saveDns() async {
    final want = _dnsMode == DnsMode.custom ? (resolverFrom(_customDns) ?? '') : '';
    if (want == (_config?.settings.customDns ?? '')) return;
    _config ??= Config();
    _config!.ensureSettings().customDns = want;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  /// Takes the saved resolver of a Config that came from the service into the
  /// DNS row, so it shows what the tunnel will use.
  void _dnsFromConfig() {
    final saved = resolverFrom(_config?.settings.customDns ?? '');
    if (saved == null) return;
    _dnsMode = DnsMode.custom;
    _customDns = saved;
  }

  void setLaunchAtStartup(bool value) {
    if (_launchAtStartup != value) {
      _launchAtStartup = value;
      notifyListeners();
    }
  }

  void setGreetingName(String name) {
    if (_greetingName != name) {
      _greetingName = name;
      notifyListeners();
      _persistUi(soon: true);
    }
  }

  LocationReader? _locationReader;
  LocationStatus _locationStatus = LocationStatus.unavailable;
  int _locationRun = 0;

  /// Where the "Detect city from this device" switch stands: off, or what the
  /// last try came to.
  LocationStatus get locationStatus => _detectCity ? _locationStatus : LocationStatus.off;

  /// Gives the controller a way to ask the device where it is, and asks now. Only
  /// the real app does this, so a test never starts a process.
  void useLocationReader(LocationReader reader) {
    _locationReader = reader;
    unawaited(detectLocation());
  }

  /// Asks the device for its position and turns it into a city and a country with
  /// the offline table. The position is dropped at once. When it cannot be had
  /// the city stays what the user typed, and the status says why.
  Future<void> detectLocation() async {
    if (!_detectCity) return;
    final reader = _locationReader;
    final table = CityTable.instance;
    if (reader == null || table == null) {
      _showTyped();
      _locationStatus = LocationStatus.unavailable;
      notifyListeners();
      return;
    }
    final run = ++_locationRun;
    _locationStatus = LocationStatus.looking;
    notifyListeners();
    final result = await reader();
    // A newer try, or the switch turned off meanwhile, makes this answer stale.
    if (_isDisposed || run != _locationRun || !_detectCity) return;
    final city = result.outcome == LocationOutcome.found ? table.nearest(result.lat, result.lon) : null;
    if (city != null) {
      _city = city.name;
      _countryCode = city.country;
      _locationStatus = LocationStatus.found;
    } else {
      _showTyped();
      _locationStatus = result.outcome == LocationOutcome.denied ? LocationStatus.denied : LocationStatus.unavailable;
    }
    notifyListeners();
  }

  /// Back to the city the user typed, when the device cannot say.
  void _showTyped() {
    _city = _typedCity;
    _countryCode = _typedCountry;
  }

  void setDetectCity(bool value) {
    if (_detectCity != value) {
      _detectCity = value;
      _locationRun++; // any try still running is stale now
      // Turning it off keeps what the field shows: from here on it is the user's.
      if (!value) {
        _typedCity = _city;
        _typedCountry = _countryCode;
      }
      notifyListeners();
      _persistUi();
      if (value) unawaited(detectLocation());
    }
  }

  void setCity(String value) {
    if (_city != value) {
      _city = value;
      _typedCity = value;
      notifyListeners();
      _persistUi(soon: true);
    }
  }

  void setCountryCode(String code) {
    if (_countryCode != code) {
      _countryCode = code;
      _typedCountry = code;
      notifyListeners();
      _persistUi();
    }
  }

  Future<void> setKillSwitch(bool value) async {
    _config ??= Config();
    _config!.ensureSettings().killSwitch = value;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<void> setAutoReconnect(bool value) async {
    _config ??= Config();
    _config!.ensureSettings().autoReconnect = value;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<void> setAllowLocalNetwork(bool value) async {
    _config ??= Config();
    _config!.ensureSettings().allowLocalNetwork = value;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<void> setUpdateCheckRule(bool on) => _setUpdateRule((st) => st.updateCheckOff = !on);
  Future<void> setBackgroundDownloadRule(bool on) => _setUpdateRule((st) => st.backgroundDownloadOff = !on);
  Future<void> setKeepPreviousCoreRule(bool on) => _setUpdateRule((st) => st.previousCoreOff = !on);

  /// The rules act at once in the service, so they go out like the safety switches.
  Future<void> _setUpdateRule(void Function(Settings) change) async {
    _config ??= Config();
    change(_config!.ensureSettings());
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<void> updateActiveQuotaPlan({
    required int capGb,
    required int billingDay,
    required CountsMode counts,
  }) async {
    final srv = activeServer;
    if (srv == null || _config == null) return;
    srv.ensureQuota()
      ..capGb = capGb
      ..billingDay = billingDay
      ..counts = counts;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<void> eraseAllData() async {
    if (_status.phase != Phase.PHASE_IDLE && _client != null) {
      try {
        await _client!.disconnect();
      } catch (e) {
        _logError(e);
      }
    }
    _config = Config(
      version: Int64(1),
      settings: Settings(
        killSwitch: false,
        autoReconnect: true,
        allowLocalNetwork: true,
      ),
    );
    _hasServers = false;
    _dnsMode = DnsMode.tunnelDefault;
    _customDns = '';
    // The window starts fresh too: looks, greeting and the file that remembers them.
    _uiSaveTimer?.cancel();
    _themeMode = ThemeMode.system;
    _locale = null;
    _greetingName = '';
    _detectCity = true;
    _city = _countryCode = _typedCity = _typedCountry = '';
    _locationRun++;
    // Fresh means the setup is due again.
    _setupDone = false;
    await _uiStore?.erase();
    // The pairing with the sync server goes too: the token and the saved session, no network.
    await _sync.forgetLocal();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  /// Counts every press of a tab, also on the tab that is already open: a page that was opened
  /// on top of a tab (Updates, Licences, Privacy, Diagnostics) has to close when a tab is
  /// pressed, whichever one, and the index alone does not change when it is the same tab.
  int get tabTaps => _tabTaps;
  int _tabTaps = 0;

  void setTab(int index) {
    _tabTaps++;
    _activeTabIndex = index;
    notifyListeners();
  }

  UiState get uiState => projectState(_status, hasServers: _hasServers);
  AndroidSessionAnomaly get androidAnomaly => projectAndroidAnomaly(_status);

  Server? get activeServer {
    if (_config == null || _config!.servers.isEmpty) return null;
    final activeId = _status.activeServerId.isNotEmpty
        ? _status.activeServerId
        : (_status.chosenServerId.isNotEmpty
            ? _status.chosenServerId
            : _config!.chosenServerId);
    return _config!.servers.firstWhere(
      (s) => s.id == activeId,
      orElse: () => _config!.servers.first,
    );
  }

  /// The version the service said in Hello, which is not the window's own while an update is
  /// half done. Until the service has said it, the window's version stands in.
  String get serviceVersion => _serviceVersion.isEmpty ? appVersion : _serviceVersion;
  String _serviceVersion;

  /// The Xray version: the update state knows it on Windows, Hello says it on both platforms
  /// (Android has no update state, so Hello is the only source there).
  String get xrayVersion {
    final updated = coreUpdateState.currentVersion;
    return updated.isNotEmpty ? updated : _xrayVersion;
  }

  String _xrayVersion = '';

  void attachClient(
    CoreClient newClient, {
    Status? initialStatus,
    String? serviceVersion,
    String? xrayVersion,
    PlatformChannelTransport? platformTransport,
  }) {
    if (_isDisposed) return;
    _eventSub?.cancel();
    _client = newClient;
    if (serviceVersion != null) _serviceVersion = serviceVersion;
    if (xrayVersion != null) _xrayVersion = xrayVersion;
    if (platformTransport != null) {
      _platformTransport = platformTransport;
      unawaited(refreshSystemLockdown());
    }
    service.setStatus(ServiceStatus.running);
    if (initialStatus != null) {
      _status = initialStatus;
      _syncAndroidAnomaly(initialStatus);
    }
    _initClient();
    notifyListeners();
  }

  void _initClient() {
    if (_client == null) return;
    final activeClient = _client!;
    _eventSub = activeClient.events.listen(
      _handleEvent,
      onError: _logError,
    );
    unawaited(activeClient.closed.then((_) {
      if (!_isDisposed && identical(_client, activeClient)) {
        service.setStatus(ServiceStatus.notRunning);
      }
    }));
    unawaited(_refreshConfig());
    unawaited(_subscribeToFeeds(activeClient));
  }

  /// The service only pushes throughput and log lines to a client that asked
  /// for them, and nothing else asks. A service restart gives a new client, so
  /// this runs on every attach. Lines already in the service's buffers arrive
  /// right away, which is how the log shows what happened before the window
  /// opened. The Xray access log is a separate ring, so it needs its own call.
  Future<void> _subscribeToFeeds(CoreClient client) async {
    try {
      await client.subscribe(Subscription(
        topics: [Topic.TOPIC_THROUGHPUT, Topic.TOPIC_LOGS],
        logSource: LogSource.LOG_SOURCE_CHARON_CORE,
        minLevel: LogLevel.LOG_LEVEL_INFO,
      ));
      await client.subscribe(Subscription(
        topics: [Topic.TOPIC_LOGS],
        logSource: LogSource.LOG_SOURCE_XRAY_ACCESS,
        minLevel: LogLevel.LOG_LEVEL_INFO,
      ));
    } catch (e) {
      _logError(e);
    }
  }

  Future<List<int>?> requestDiagnosticsBytes() async {
    if (_client == null) return null;
    try {
      final res = await _client!.exportDiagnostics();
      if (res.hasDiagnostics()) {
        return res.diagnostics;
      }
    } catch (e) {
        _logError(e);
      }
    return null;
  }

  Future<void> _refreshConfig() async {
    if (_client == null) return;
    try {
      final res = await _client!.getConfig();
      if (res.hasConfig()) {
        final currentVer = _config?.version ?? Int64.ZERO;
        if (_config == null || res.config.version > currentVer) {
          _config = res.config;
          _hasServers = res.config.servers.isNotEmpty;
          _dnsFromConfig();
          notifyListeners();
        }
      }
    } catch (_) {
      // Fakecore or initial connect may not have config yet
    }
  }

  /// For tests: an event as if it came from the core.
  @visibleForTesting
  void handleEvent(Event event) => _handleEvent(event);

  void _handleEvent(Event event) {
    if (_isDisposed) return;
    if (event.hasNotice()) {
      _notices.add(event.notice);
      return;
    }
    if (event.hasStatusChanged()) {
      _status = event.statusChanged;
      _syncAndroidAnomaly(_status);
      _onStatus(_status);
      if (_status.phase == Phase.PHASE_IDLE) {
        _hasPendingSplitChanges = false;
        _pendingSplitRules.clear();
      }
      notifyListeners();
    } else if (event.hasThroughput()) {
      _recordThroughput(event.throughput);
      notifyListeners();
    } else if (event.hasQuotaChanged()) {
      _quota = event.quotaChanged;
      notifyListeners();
    } else if (event.hasLogs()) {
      addLogBatch(event.logs);
    } else if (event.hasUpdateState()) {
      if (event.updateState.kind == UpdateKind.UPDATE_KIND_CORE) {
        _coreUpdateState = event.updateState;
      } else {
        _appUpdateState = event.updateState;
      }
      notifyListeners();
    }
  }

  void addLogBatch(LogBatch batch) {
    final target = batch.source == LogSource.LOG_SOURCE_CHARON_CORE ? _coreLogs : _xrayLogs;
    if (batch.dropped > 0) {
      if (batch.source == LogSource.LOG_SOURCE_CHARON_CORE) {
        _coreDroppedCount += batch.dropped;
      } else {
        _xrayDroppedCount += batch.dropped;
      }
    }
    target.addAll(batch.lines);
    if (target.length > maxLogLines) {
      target.removeRange(0, target.length - maxLogLines);
    }
    notifyListeners();
  }

  void clearLogs({LogSource? source}) {
    if (source == null || source == LogSource.LOG_SOURCE_XRAY_ACCESS) {
      _xrayLogs.clear();
      _xrayDroppedCount = 0;
    }
    if (source == null || source == LogSource.LOG_SOURCE_CHARON_CORE) {
      _coreLogs.clear();
      _coreDroppedCount = 0;
    }
    notifyListeners();
  }

  Future<void> subscribeLogs({
    LogSource source = LogSource.LOG_SOURCE_UNSPECIFIED,
    LogLevel minLevel = LogLevel.LOG_LEVEL_INFO,
  }) async {
    if (_client == null) return;
    try {
      await _client!.subscribe(Subscription(
        topics: [Topic.TOPIC_LOGS],
        logSource: source,
        minLevel: minLevel,
      ));
    } catch (e) {
        _logError(e);
      }
  }

  void updateStatus(Status status) {
    _status = status;
    _syncAndroidAnomaly(status);
    _onStatus(status);
    notifyListeners();
  }

  void updateConfig(Config config) {
    _config = config;
    _hasServers = config.servers.isNotEmpty;
    _dnsFromConfig();
    notifyListeners();
  }

  void updateThroughput(Throughput throughput) {
    _recordThroughput(throughput);
    notifyListeners();
  }

  Future<bool> prepareVpn() async {
    if (_platformTransport == null) {
      _hasVpnPermission = true;
      notifyListeners();
      return true;
    }
    final granted = await _platformTransport!.prepareVpn();
    _hasVpnPermission = granted;
    notifyListeners();
    return granted;
  }

  /// The notification prompt of Android 13 and newer. Off Android there is nothing to ask.
  Future<bool> requestNotifications() async {
    final t = _platformTransport;
    return t == null ? true : t.requestNotifications();
  }

  Future<bool> allowVpnAgain() async {
    final granted = await prepareVpn();
    if (granted) {
      _anotherVpnTookOver = false;
      _stoppedByAndroid = false;
      await connect();
    }
    return granted;
  }

  Future<bool> openVpnSettings() async {
    if (_platformTransport == null) return false;
    return _platformTransport!.openVpnSettings();
  }

  Future<void> connect() async {
    if (_platformTransport != null) {
      final granted = await prepareVpn();
      if (!granted) return;
    }
    _anotherVpnTookOver = false;
    _stoppedByAndroid = false;
    if (_client != null) await _client!.connect();
  }

  Future<void> disconnect() async {
    if (_client != null) await _client!.disconnect();
  }

  Future<void> cancel() async {
    if (_client != null) await _client!.cancel();
  }

  Future<void> retryNow() async {
    if (_client != null) await _client!.retryNow();
  }

  Future<void> release() async {
    if (_client != null) await _client!.release();
  }

  Future<void> switchNow() async {
    if (_client != null) await _client!.switchNow();
  }

  /// "Try SRV-01": go back to a server the core left on its own.
  Future<void> trySrv(String serverId) async {
    if (_client != null) await _client!.trySrv(serverId);
  }

  Future<bool> addServer(Server server) async {
    _config ??= Config();
    if (_config!.servers.length >= 32) return false;
    _config!.servers.add(server);
    if (_config!.chosenServerId.isEmpty) {
      _config!.chosenServerId = server.id;
    }
    _hasServers = true;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
    return true;
  }

  Future<void> updateServer(Server updated) async {
    if (_config == null) return;
    final idx = _config!.servers.indexWhere((s) => s.id == updated.id);
    if (idx < 0) return;
    _config!.servers[idx] = updated;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<bool> deleteServer(String serverId) async {
    if (_config == null) return false;
    // Cannot delete active server while connected
    if (_status.phase != Phase.PHASE_IDLE &&
        (_status.activeServerId == serverId || _status.chosenServerId == serverId)) {
      return false;
    }
    _config!.servers.removeWhere((s) => s.id == serverId);
    _hasServers = _config!.servers.isNotEmpty;
    if (_config!.chosenServerId == serverId) {
      _config!.chosenServerId = _config!.servers.isNotEmpty ? _config!.servers.first.id : '';
    }
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
    return true;
  }

  /// Puts a deleted server back at its place in the failover order. [wasChosen]
  /// makes it the chosen server again, as it was before the delete. A server
  /// that is there already, or no room left, is left alone.
  Future<bool> restoreServer(Server server, int index, {bool wasChosen = false}) async {
    if (_config == null || _config!.servers.length >= 32) return false;
    if (_config!.servers.any((s) => s.id == server.id)) return false;
    _config!.servers.insert(index.clamp(0, _config!.servers.length), server);
    _hasServers = true;
    if (wasChosen) _config!.chosenServerId = server.id;
    _bumpConfigVersion();
    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
    return true;
  }

  ToastMessage? _toast;

  /// The toast at the bottom of the window, null when none is showing.
  ToastMessage? get toast => _toast;

  /// Shows [message] in place of any toast that is showing. The toast bar hides
  /// it again after its lifetime, so no timer outlives the window.
  void showToast(ToastMessage message) {
    _toast = message;
    notifyListeners();
  }

  /// Hides [only] when it is still the one showing (a newer toast stays), or
  /// whatever is showing when [only] is null.
  void dismissToast([ToastMessage? only]) {
    if (_toast == null || (only != null && !identical(_toast, only))) return;
    _toast = null;
    notifyListeners();
  }

  Future<void> selectServer(String serverId) async {
    if (_config == null) return;
    _config!.chosenServerId = serverId;
    _config!.version += Int64(1);
    if (_status.phase != Phase.PHASE_IDLE) {
      if (_client != null) await _client!.moveTo(serverId);
    } else {
      if (_client != null) {
        try {
          await _client!.setConfig(_config!);
        } catch (e) {
        _logError(e);
      }
      }
    }
    notifyListeners();
  }

  /// Applies a verified [SyncPayload] to local state and pushes the new
  /// [Config] to the service with `version = localVersion + 1` (SY6, section 3).
  Future<void> applySyncPayload(SyncPayload payload) async {
    final prevVer = _config?.version ?? Int64.ZERO;
    final baseVer = prevVer > _status.configVersion ? prevVer : _status.configVersion;

    final nextCfg = payload.hasConfig() ? payload.config.deepCopy() : Config();
    nextCfg.version = baseVer + Int64(1);
    // Only the three safety switches sync (SYNC6). The update rules and the
    // resolver are this device's own, so a pull must not reset them.
    final mine = _config?.settings;
    if (mine != null) {
      nextCfg.ensureSettings()
        ..updateCheckOff = mine.updateCheckOff
        ..backgroundDownloadOff = mine.backgroundDownloadOff
        ..previousCoreOff = mine.previousCoreOff
        ..customDns = mine.customDns;
    }
    _config = nextCfg;
    _hasServers = nextCfg.servers.isNotEmpty;

    if (payload.hasUi()) {
      _themeMode = syncThemeToThemeMode(payload.ui.theme);
      _locale = syncLanguageToLocale(payload.ui.language);
      _persistUi();
    }

    if (_client != null) {
      try {
        await _client!.setConfig(_config!);
      } catch (e) {
        _logError(e);
      }
    }
    notifyListeners();
  }

  Future<bool> enrollSyncServer({
    required String serverUrl,
    required String bootstrapSecret,
    required String deviceName,
    String? pin,
    bool allowLoopbackHttpForTests = false,
  }) {
    return _sync.enrollFirstDevice(
      serverUrl: serverUrl,
      bootstrapSecret: bootstrapSecret,
      deviceName: deviceName,
      pin: pin,
      allowLoopbackHttpForTests: allowLoopbackHttpForTests,
    );
  }

  Future<SyncPairingTicket?> issueSyncPairingCode() {
    return _sync.issuePairingCode();
  }

  Future<bool> pairSyncWithCode({
    required String serverUrl,
    required String code,
    required String deviceName,
    String? pin,
    bool allowLoopbackHttpForTests = false,
  }) {
    return _sync.pairWithCode(
      serverUrl: serverUrl,
      code: code,
      deviceName: deviceName,
      pin: pin,
      allowLoopbackHttpForTests: allowLoopbackHttpForTests,
    );
  }

  Future<SyncVaultMeta?> readSyncVaultMeta() => _sync.readVaultMeta();

  Future<bool> verifySyncPassphrase(String passphrase) => _sync.verifyPassphrase(passphrase);

  Future<bool> pushSyncVault(String passphrase) {
    return _sync.push(
      passphrase: passphrase,
      localConfig: _config,
      themeMode: _themeMode,
      locale: _locale,
    );
  }

  Future<bool> pullSyncVault(String passphrase, {bool allowOlderRevision = false}) async {
    final payload = await _sync.pull(
      passphrase: passphrase,
      allowOlderRevision: allowOlderRevision,
    );
    if (payload == null) return false;
    await applySyncPayload(payload);
    return true;
  }

  Future<bool> resolveSyncConflict(
    SyncConflictChoice choice, {
    String? passphrase,
  }) async {
    final payload = await _sync.resolveConflict(
      choice: choice,
      passphrase: passphrase,
      localConfig: _config,
      themeMode: _themeMode,
      locale: _locale,
    );
    if (payload != null) {
      await applySyncPayload(payload);
      return true;
    }
    return _sync.state == SyncState.paired;
  }

  Future<void> unpairSyncDevice() {
    return _sync.unpairThisDevice();
  }

  Future<bool> backupVaultToFile(File target, String passphrase) {
    return _sync.exportToFile(
      target: target,
      passphrase: passphrase,
      localConfig: _config,
      themeMode: _themeMode,
      locale: _locale,
    );
  }

  Future<bool> restoreVaultFromFile(File source, String passphrase) async {
    final payload = await _sync.importFromFile(
      source: source,
      passphrase: passphrase,
    );
    if (payload == null) return false;
    await applySyncPayload(payload);
    return true;
  }

  @override
  void dispose() {
    _isDisposed = true;
    _sync.removeListener(_onSyncChanged);
    _sync.dispose();
    service.removeListener(_onSyncChanged);
    service.dispose();
    _eventSub?.cancel();
    unawaited(_notices.close());
    // A name typed a moment ago is still waiting to be written: write it now.
    if (_uiSaveTimer?.isActive ?? false) {
      _uiSaveTimer!.cancel();
      unawaited(_uiStore?.save(_uiPrefsNow));
    }
    super.dispose();
  }
}
