"""Exercise the promotion gate with no credentials or network."""
import hashlib
import unittest
from unittest.mock import patch

import preserve_node as node

RAW = b'{"schemaVersion": 2, "manifests": []}\n'
DIGEST = "sha256:" + hashlib.sha256(RAW).hexdigest()
FOUND = (200, RAW)
MISSING = (404, b'{"errors":[{"code":"MANIFEST_UNKNOWN"}]}')
OTHER = (200, b"other index")


@patch.object(node, "NODE", DIGEST)
class RollbackTest(unittest.TestCase):
    def setUp(self):
        mock = patch.object(node, "request")
        self.request = mock.start()
        self.addCleanup(mock.stop)

    def test_preserves_pinned_bytes_then_reads_back(self):
        self.request.side_effect = [MISSING, FOUND, FOUND, (201, b""), FOUND]
        node.preserve("test")
        calls = self.request.call_args_list
        self.assertEqual([(m, path.split("/")[-1]) for (m, path, *_), _ in calls], [
            ("GET", "node-final"), ("GET", "latest"), ("GET", DIGEST),
            ("PUT", "node-final"), ("GET", "node-final"),
        ])
        _, _, headers, raw = calls[3].args
        self.assertEqual(headers["Content-Type"], node.INDEX)
        self.assertEqual(headers["If-None-Match"], "*")
        self.assertEqual(raw, RAW)

    def test_later_push_only_checks_rollback(self):
        self.request.return_value = FOUND
        node.preserve("test")
        self.request.assert_called_once()
        self.assertEqual(self.request.call_args.args[0], "GET")

    def test_never_replace_another_index_or_guess_at_absence(self):
        for replies in [[OTHER], [(403, b"")], [(500, b"")], [(404, b'{"errors":[]}')],
                        [MISSING, OTHER], [MISSING, FOUND, OTHER]]:
            with self.subTest(replies=replies):
                self.request.reset_mock()
                self.request.side_effect = replies
                with self.assertRaises(RuntimeError):
                    node.preserve("test")
                self.assertTrue(all(call.args[0] == "GET" for call in self.request.call_args_list))

    def test_failed_or_unverified_copy_blocks_promotion(self):
        for replies in [[(412, b"")], [(201, b""), OTHER], [(201, b""), MISSING]]:
            with self.subTest(replies=replies):
                self.request.side_effect = [MISSING, FOUND, FOUND, *replies]
                with self.assertRaises(RuntimeError):
                    node.preserve("test")


if __name__ == "__main__":
    unittest.main()
