import 'account.dart';
import 'apikey.dart';
import 'config.dart';
import 'http_client.dart';
import 'logout.dart';
import 'qrcode/index.dart';
import 'settings/opaque.dart';
import 'settings/session.dart';
import 'signin/opaque.dart';
import 'signup/opaque.dart';
import 'token_manager.dart';
export 'account.dart' show Account, AuthResult;
export 'apikey.dart';
export 'config.dart' show Branch, Platform, JsonMap;
export 'qrcode/index.dart';
export 'signup/opaque.dart'
    show OpaqueClient, OpaqueRegistrationStart, OpaqueLoginStart;
export 'opaque/flutter.dart' show FlutterOpaqueClient;
export 'token_manager.dart' show StorageAdapter;

class NovyseAuthOptions {
  const NovyseAuthOptions({
    required this.platform,
    this.branch = Branch.production,
    this.baseUrl,
    this.appVersion,
    this.onUpdateRequired,
    this.correlationId,
  });

  final Platform platform;
  final Branch branch;
  final Uri? baseUrl;
  final String? appVersion;
  final void Function(String? minVersion)? onUpdateRequired;

  /// Returns the correlation identifier to send with each request, if any.
  final String? Function()? correlationId;
}

class NovyseAuth {
  NovyseAuth(NovyseAuthOptions options) {
    final appVersion = options.appVersion;
    final api = AuthApi(
      options.baseUrl ?? Uri.https(authDomain(options.branch)),
      createDefaultClient(options.platform),
      headers: appVersion == null || appVersion.isEmpty
          ? const {}
          : {'x-app-version': appVersion},
      onUpdateRequired: options.onUpdateRequired,
      correlationId: options.correlationId,
    );
    final tokens = TokenManager(api, options.platform);
    token = TokenApi(tokens);
    signin = OpaqueSignIn(api, tokens, options.platform);
    signup = OpaqueSignUp(api);
    settings = SettingsApi(
      OpaqueSettings(api, tokens),
      SessionSettings(api, tokens),
    );
    account = Account(api, tokens);
    apikey = ApiKey(api, tokens);
    qrcode = QrCode(api, tokens, options.platform);
    logout = Logout(api, tokens).logout;
  }

  late final TokenApi token;
  late final OpaqueSignIn signin;
  late final OpaqueSignUp signup;
  late final SettingsApi settings;
  late final Account account;
  late final ApiKey apikey;
  late final QrCode qrcode;
  late final Future<bool> Function() logout;
}

class TokenApi {
  const TokenApi(this.manager);
  final TokenManager manager;
  Future<String?> get({bool forceRefresh = false}) =>
      manager.get(forceRefresh: forceRefresh);
  void onUpdate(void Function(String?) callback) => manager.onUpdate(callback);
  void onInvalidSession(void Function(String reason) callback) =>
      manager.onInvalidSession = callback;
}

class SettingsApi {
  const SettingsApi(this.opaque, this.session);
  final OpaqueSettings opaque;
  final SessionSettings session;
}
