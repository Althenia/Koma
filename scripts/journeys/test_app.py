"""Resize contract at the macOS accessibility bridge boundary."""

import itertools
import unittest
from unittest.mock import Mock, patch

from app import World


class ResizeTests(unittest.TestCase):
    def setUp(self):
        self.world = World.__new__(World)
        self.world.process = None
        self.world.call = Mock()
        self.world.settle = Mock()
        self.world.tree = Mock(return_value=[{"id": "nav-0"}])
        self.world.window = [0, 39, 800, 632]
        self.enterContext(patch("app.time.monotonic", side_effect=itertools.count()))
        self.enterContext(patch("app.time.sleep"))

    def test_missing_window_before_write_recovers_and_reads_actual_size(self):
        self.world.call.side_effect = [{"ok": False}, {"window": [0, 39, 1200, 832]}]
        self.assertEqual(self.world.resize(800, 600), (800, 600))
        self.assertEqual(self.world.call.call_count, 2)
        self.world.call.assert_called_with(op="resize", w=800, h=632)

    def test_lost_window_after_write_never_replays_resize(self):
        self.world.call.return_value = {"window": self.world.window}
        self.world.tree.return_value = []
        with self.assertRaisesRegex(AssertionError, "no window after resizing"):
            self.world.resize(800, 600)
        self.world.call.assert_called_once()

    def test_persistent_absence_fails_with_requested_size(self):
        self.world.call.return_value = {"ok": False}
        with self.assertRaisesRegex(AssertionError, "no accessible Koma window.*800x600"):
            self.world.resize(800, 600)
        self.world.settle.assert_not_called()

    def test_unknown_response_is_not_retryable(self):
        self.world.call.return_value = {"error": "unknown"}
        with self.assertRaisesRegex(AssertionError, "unexpected resize response"):
            self.world.resize(800, 600)
        self.world.call.assert_called_once()
