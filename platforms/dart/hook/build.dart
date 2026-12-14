import 'package:flutter_rust_bridge_hooks/flutter_rust_bridge_hooks.dart';

void main(List<String> args) async {
  await build(args, (input, output) async {
    await const FlutterRustBridgeNativeAssetsBuilder(
      cratePath: 'rust',
      extraCargoEnvironmentVariables: {
        'CARGO_PROFILE_RELEASE_OPT_LEVEL': 's',
        'CARGO_PROFILE_RELEASE_LTO': 'fat',
        'CARGO_PROFILE_RELEASE_CODEGEN_UNITS': '1',
        'CARGO_PROFILE_RELEASE_PANIC': 'abort',
        'CARGO_PROFILE_RELEASE_STRIP': 'symbols',
        'CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP': 'none',
      },
    ).run(input: input, output: output);
  });
}
