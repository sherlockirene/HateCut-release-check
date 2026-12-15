import unittest

import importlib.util
from pathlib import Path

spec = importlib.util.spec_from_file_location("speech_worker", Path(__file__).with_name("speech-worker.py"))
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class AlignmentBoundaryTest(unittest.TestCase):
    def test_only_clips_the_small_first_start_with_a_positive_end(self):
        self.assertEqual(worker.funasr_spans([[-30, 40], [40, 100]], 200), [(0, 40), (40, 100)])
        for spans in ([[-31, 40]], [[-10, 0]], [[-10, 201]], [[10, 20], [-10, 30]]):
            self.assertEqual(worker.funasr_spans(spans, 200), [tuple(span) for span in spans])
