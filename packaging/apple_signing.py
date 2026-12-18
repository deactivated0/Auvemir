#!/usr/bin/env python3
"""Optional Apple distribution signing. Secrets are supplied only through the environment."""
import argparse
import base64
import datetime
import fnmatch
import json
import os
from pathlib import Path
import plistlib
import secrets
import subprocess
import tempfile


def run(args, capture=False):
    result = subprocess.run([str(arg) for arg in args], stdout=subprocess.PIPE if capture else None,
                            stderr=subprocess.PIPE if capture else None, env=child_environment(), check=False)
    if result.returncode:
        raise RuntimeError(f"{Path(str(args[0])).name} failed with exit code {result.returncode}")
    return result.stdout if capture else None


def child_environment():
    return {key: value for key, value in os.environ.items() if not key.startswith("AUVEMIR_")}


def required(*names):
    missing = [name for name in names if not os.environ.get(name)]
    if missing:
        raise ValueError("Missing signing settings: " + ", ".join(missing))
    return [os.environ[name] for name in names]


def decode_secret(value, path):
    try:
        data = base64.b64decode(value, validate=True)
    except ValueError:
        raise ValueError("Invalid base64 signing material") from None
    if not data:
        raise ValueError("Empty signing material")
    path.write_bytes(data)
    path.chmod(0o600)


class SigningKeychain:
    def __init__(self, directory, certificate, password, identity):
        self.directory, self.certificate = directory, certificate
        self.password, self.identity = password, identity
        self.path = directory / "signing.keychain-db"
        self.key = secrets.token_hex(32)
        self.created = False

    def __enter__(self):
        try:
            p12 = self.directory / "certificate.p12"
            decode_secret(self.certificate, p12)
            run(["security", "create-keychain", "-p", self.key, self.path], capture=True)
            self.created = True
            run(["security", "unlock-keychain", "-p", self.key, self.path], capture=True)
            run(["security", "import", p12, "-k", self.path, "-P", self.password,
                 "-T", "/usr/bin/codesign"], capture=True)
            p12.unlink()
            run(["security", "set-key-partition-list", "-S", "apple-tool:,apple:,codesign:",
                 "-s", "-k", self.key, self.path], capture=True)
            identities = run(["security", "find-identity", "-v", "-p", "codesigning", self.path], capture=True).decode()
            if f'"{self.identity}"' not in identities:
                raise ValueError("Signing identity was not found in the imported certificate")
            return self
        except BaseException:
            self.close()
            raise

    def close(self):
        if self.created:
            subprocess.run(["security", "delete-keychain", str(self.path)], env=child_environment(),
                           capture_output=True, check=False)
            self.created = False

    def __exit__(self, *_):
        self.close()

    def sign(self, path, *options):
        run(["codesign", "--force", "--sign", self.identity, "--keychain", self.path, *options, path], capture=True)
        run(["codesign", "--verify", "--deep", "--strict", path], capture=True)


def profile_entitlements(profile, bundle_id, now=None):
    now = now or datetime.datetime.now(datetime.timezone.utc)
    expiry = profile.get("ExpirationDate")
    if not isinstance(expiry, datetime.datetime) or expiry.replace(tzinfo=datetime.timezone.utc) <= now:
        raise ValueError("Provisioning profile is expired or has no expiration")
    entitlements = dict(profile.get("Entitlements", {}))
    if entitlements.get("get-task-allow", False):
        raise ValueError("Use a distribution profile with get-task-allow disabled")
    identifier = entitlements.get("application-identifier", "")
    prefix, separator, pattern = identifier.partition(".")
    if not separator or not fnmatch.fnmatchcase(bundle_id, pattern):
        raise ValueError("Provisioning profile does not match the application bundle identifier")
    team = entitlements.get("com.apple.developer.team-identifier")
    if not team or prefix != team:
        raise ValueError("Provisioning profile team identifier does not match")
    entitlements["application-identifier"] = f"{prefix}.{bundle_id}"
    if "keychain-access-groups" in entitlements:
        entitlements["keychain-access-groups"] = [
            group.replace("*", bundle_id) for group in entitlements["keychain-access-groups"]
        ]
    return entitlements


def macos(app, dmg, archive):
    cert, password, identity, apple_id, team, app_password = required(
        "AUVEMIR_MAC_CERT_BASE64", "AUVEMIR_MAC_CERT_PASSWORD", "AUVEMIR_MAC_SIGN_IDENTITY",
        "AUVEMIR_APPLE_ID", "AUVEMIR_APPLE_TEAM_ID", "AUVEMIR_APPLE_APP_PASSWORD")
    with tempfile.TemporaryDirectory(prefix="auvemir-sign-") as tmp:
        temp = Path(tmp)
        entitlements = temp / "entitlements.plist"
        entitlements.write_bytes(plistlib.dumps({"com.apple.security.device.audio-input": True}))
        def notarize(path):
            result = run(["xcrun", "notarytool", "submit", path, "--wait", "--output-format", "json",
                          "--apple-id", apple_id, "--team-id", team, "--password", app_password], capture=True)
            if json.loads(result).get("status") != "Accepted":
                raise RuntimeError("Apple notarization was not accepted")
        with SigningKeychain(temp, cert, password, identity) as key:
            key.sign(app, "--options", "runtime", "--timestamp", "--entitlements", entitlements)
            submission = temp / "submission.zip"
            run(["ditto", "-c", "-k", "--keepParent", app, submission])
            notarize(submission)
            run(["xcrun", "stapler", "staple", app])
            run(["xcrun", "stapler", "validate", app])
            archive.unlink(missing_ok=True)
            dmg.unlink(missing_ok=True)
            run(["ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", app, archive])
            run(["hdiutil", "create", "-volname", "Auvemir", "-srcfolder", app, "-ov", "-format", "UDZO", dmg])
            key.sign(dmg, "--timestamp")
            notarize(dmg)
            run(["xcrun", "stapler", "staple", dmg])
            run(["xcrun", "stapler", "validate", dmg])


def ios(unsigned, signed):
    cert, password, identity, profile_data = required(
        "AUVEMIR_IOS_CERT_BASE64", "AUVEMIR_IOS_CERT_PASSWORD",
        "AUVEMIR_IOS_SIGN_IDENTITY", "AUVEMIR_IOS_PROFILE_BASE64")
    with tempfile.TemporaryDirectory(prefix="auvemir-ios-sign-") as tmp:
        temp = Path(tmp)
        profile = temp / "profile.mobileprovision"
        decode_secret(profile_data, profile)
        parsed = plistlib.loads(run(["security", "cms", "-D", "-i", profile], capture=True))
        run(["ditto", "-x", "-k", unsigned, temp / "unpacked"])
        payload = temp / "unpacked" / "Payload"
        apps = list(payload.glob("*.app"))
        if len(apps) != 1:
            raise ValueError("Expected one application in the IPA")
        app = apps[0]
        if list(app.rglob("*.framework")) or list(app.rglob("*.appex")):
            raise ValueError("Nested code requires separate signing")
        info = plistlib.loads((app / "Info.plist").read_bytes())
        entitlements = profile_entitlements(parsed, info["CFBundleIdentifier"])
        ent = temp / "entitlements.plist"
        ent.write_bytes(plistlib.dumps(entitlements))
        (app / "embedded.mobileprovision").write_bytes(profile.read_bytes())
        with SigningKeychain(temp, cert, password, identity) as key:
            key.sign(app, "--timestamp=none", "--generate-entitlement-der", "--entitlements", ent)
            prefix = temp / "signing-certificate"
            run(["codesign", "--display", f"--extract-certificates={prefix}", app], capture=True)
            if (temp / "signing-certificate0").read_bytes() not in parsed.get("DeveloperCertificates", []):
                raise ValueError("Signing certificate is not authorized by the provisioning profile")
        signed.unlink(missing_ok=True)
        run(["ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", payload, signed])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="platform", required=True)
    mac = sub.add_parser("macos")
    for name in ("app", "dmg", "archive"):
        mac.add_argument(name, type=Path)
    phone = sub.add_parser("ios")
    phone.add_argument("unsigned", type=Path)
    phone.add_argument("signed", type=Path)
    args = parser.parse_args()
    try:
        if args.platform == "macos":
            macos(args.app, args.dmg, args.archive)
        else:
            ios(args.unsigned, args.signed)
    except (ValueError, RuntimeError, OSError, KeyError) as error:
        raise SystemExit(str(error)) from None
