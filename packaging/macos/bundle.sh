#!/usr/bin/env bash
# texter.app 번들을 만들고 서명한 뒤 zip 으로 묶는다.
#   사용: packaging/macos/bundle.sh <실행 파일> <출력 폴더>
# 서명: 환경 변수 MACOS_CERT_P12(base64) · MACOS_CERT_PASSWORD 가 있으면 그 자체 서명 인증서로,
#       없으면 임시 서명(ad-hoc). 같은 인증서로 계속 서명해야 업데이트 후에도 입력 모니터링 권한이 유지된다.
set -euo pipefail
BIN="$1"
OUT="$2"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
APP="$OUT/texter.app"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/texter"
sed "s/__VERSION__/$VERSION/g" "$ROOT/packaging/macos/Info.plist" > "$APP/Contents/Info.plist"

# 아이콘 (임시 노란 아이콘, 결정 #26)
ICONSET="$(mktemp -d)/texter.iconset"
(cd "$ROOT" && cargo run --quiet --release --example iconset -- "$ICONSET")
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/texter.icns"

# 서명
if [ -n "${MACOS_CERT_P12:-}" ]; then
  KC="${RUNNER_TEMP:-/tmp}/texter-signing.keychain-db"
  # 보안: 서명이 끝나면 (실패해도) 인증서 · 비밀 키 파일과 임시 키체인을 지운다.
  # 같은 작업의 뒤 단계(캐시 저장 등)가 비밀 키를 볼 수 없게 한다.
  cleanup() {
    rm -f "${RUNNER_TEMP:-/tmp}/texter-cert.p12" "${RUNNER_TEMP:-/tmp}/texter-cert.pem"
    security delete-keychain "$KC" 2>/dev/null || true
  }
  trap cleanup EXIT
  KCPW="$(uuidgen)"
  security create-keychain -p "$KCPW" "$KC"
  security set-keychain-settings -lut 21600 "$KC"
  security unlock-keychain -p "$KCPW" "$KC"
  echo "$MACOS_CERT_P12" | base64 --decode > "${RUNNER_TEMP:-/tmp}/texter-cert.p12"
  security import "${RUNNER_TEMP:-/tmp}/texter-cert.p12" -k "$KC" -P "${MACOS_CERT_PASSWORD:-}" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple: -s -k "$KCPW" "$KC" > /dev/null
  security list-keychains -d user -s "$KC" $(security list-keychains -d user | tr -d '"')
  # 자체 서명 인증서를 이 빌드 서버에서만 코드 서명용으로 신뢰하게 한다
  openssl pkcs12 -in "${RUNNER_TEMP:-/tmp}/texter-cert.p12" -nokeys -clcerts -passin "pass:${MACOS_CERT_PASSWORD:-}" \
    -out "${RUNNER_TEMP:-/tmp}/texter-cert.pem" 2>/dev/null \
    || openssl pkcs12 -legacy -in "${RUNNER_TEMP:-/tmp}/texter-cert.p12" -nokeys -clcerts \
         -passin "pass:${MACOS_CERT_PASSWORD:-}" -out "${RUNNER_TEMP:-/tmp}/texter-cert.pem"
  sudo security add-trusted-cert -d -r trustRoot -p codeSign -k /Library/Keychains/System.keychain \
    "${RUNNER_TEMP:-/tmp}/texter-cert.pem" || true
  HASH="$(security find-identity -p codesigning "$KC" | awk '/\)/ {print $2; exit}')"
  if [ -n "$HASH" ] && codesign --force --sign "$HASH" --keychain "$KC" --identifier com.siwol10.texter "$APP"; then
    echo "::notice::Mac 서명: 자체 서명 인증서 ($HASH)"
  else
    echo "::warning::자체 서명 인증서로 서명하지 못해 임시 서명으로 대신합니다"
    codesign --force --sign - --identifier com.siwol10.texter "$APP"
  fi
else
  codesign --force --sign - --identifier com.siwol10.texter "$APP"
  echo "::notice::Mac 서명: 임시(ad-hoc) — 비밀값 MACOS_CERT_P12 없음"
fi
codesign --display --verbose=2 "$APP" 2>&1 | grep -E "Identifier|Authority|Signature" || true

ditto -c -k --keepParent "$APP" "$OUT/texter-macos.zip"
echo "만듦: $OUT/texter-macos.zip"
