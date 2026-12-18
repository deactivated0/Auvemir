"""Portable checks for signing configuration. No production credentials are used."""
import datetime
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging"))
import apple_signing
from windows_signing import AuthenticodeSigner


class SigningTests(unittest.TestCase):
    def profile(self):
        return {
            "ExpirationDate": datetime.datetime(2030, 1, 1),
            "Entitlements": {
                "application-identifier": "TEAM123456.org.auvemir.*",
                "com.apple.developer.team-identifier": "TEAM123456",
                "get-task-allow": False,
                "keychain-access-groups": ["TEAM123456.*"],
            },
        }

    def test_distribution_profile_is_bound_to_bundle(self):
        now = datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc)
        ent = apple_signing.profile_entitlements(self.profile(), "org.auvemir.app", now)
        self.assertEqual(ent["application-identifier"], "TEAM123456.org.auvemir.app")
        self.assertEqual(ent["keychain-access-groups"], ["TEAM123456.org.auvemir.app"])
        with self.assertRaises(ValueError):
            apple_signing.profile_entitlements(self.profile(), "org.other.app", now)

    def test_expired_and_development_profiles_are_rejected(self):
        now = datetime.datetime(2031, 1, 1, tzinfo=datetime.timezone.utc)
        with self.assertRaises(ValueError):
            apple_signing.profile_entitlements(self.profile(), "org.auvemir.app", now)
        profile = self.profile()
        profile["Entitlements"]["get-task-allow"] = True
        with self.assertRaises(ValueError):
            apple_signing.profile_entitlements(profile, "org.auvemir.app",
                datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc))

    def test_missing_or_invalid_material_fails_closed(self):
        with patch.dict(os.environ, {}, clear=True):
            with AuthenticodeSigner() as signer:
                self.assertFalse(signer.enabled)
            with self.assertRaises(ValueError):
                apple_signing.required("AUVEMIR_MISSING")
        with patch.dict(os.environ, {"AUVEMIR_WINDOWS_CERT_BASE64": "not base64",
                                     "AUVEMIR_WINDOWS_CERT_PASSWORD": "test"}, clear=True):
            with self.assertRaises(ValueError):
                with AuthenticodeSigner():
                    pass


if __name__ == "__main__":
    unittest.main()
