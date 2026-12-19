import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:novyse_auth/config.dart';

void main() {
  test('sends the default headers on every request', () async {
    late http.Request captured;
    final client = MockClient((request) async {
      captured = request;
      return http.Response('{}', 200);
    });

    final api = AuthApi(
      Uri.parse('https://auth.test'),
      client,
      headers: {'x-app-version': '1.4.1-20261214.0'},
    );

    await api.send('POST', '/signin/opaque/challenge', body: {});

    expect(captured.headers['x-app-version'], '1.4.1-20261214.0');
  });

  test('reports 426 and the minimum version', () async {
    final client = MockClient((request) async {
      return http.Response(
        '{"error":"App version mismatch","data":{"minVersion":"9.9.9"}}',
        426,
      );
    });

    String? reported;
    final api = AuthApi(
      Uri.parse('https://auth.test'),
      client,
      onUpdateRequired: (minVersion) => reported = minVersion,
    );

    await expectLater(
      api.send('POST', '/signin/opaque/challenge', body: {}),
      throwsA(
        isA<ApiException>()
            .having((error) => error.statusCode, 'statusCode', 426)
            .having((error) => error.minVersion, 'minVersion', '9.9.9'),
      ),
    );
    expect(reported, '9.9.9');
  });
}
