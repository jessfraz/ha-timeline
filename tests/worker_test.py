import unittest

from worker.identify import decide


def animal(label, x=0.2, score=0.93):
    return {
        "label": "animal",
        "conf": 0.90,
        "bbox": [x, 0.1, 0.2, 0.3],
        "processed_classification": {"class": f"test;{label}", "score": score},
    }


class Decisions(unittest.TestCase):
    def test_requires_independent_frames(self):
        decision, _ = decide([{"detections": [animal("deer"), animal("deer")]}])
        self.assertIsNone(decision["label"])
        self.assertEqual(decision["count"], 1)

    def test_single_person_hides_clip(self):
        decision, i = decide(
            [
                {"detections": [animal("deer")]},
                {"detections": [animal("deer"), {"label": "human", "conf": 0.86}]},
            ]
        )
        self.assertTrue(decision["private"])
        self.assertIsNone(i)

    def test_repeated_observation_and_count(self):
        result, index = decide(
            [
                {"detections": [animal("hare", x=0)]},
                {"detections": [animal("hare"), animal("hare", x=0.65)]},
            ]
        )
        self.assertEqual(result["count"], 2)
        self.assertEqual(result["label"], "hare")
        self.assertEqual(index, 1)

    def test_do_not_name_ambiguous_subject(self):
        decision, _ = decide(
            [
                {"detections": [animal("domestic dog")]},
                {"detections": [animal("canine family")]},
                {"detections": []},
            ]
        )
        self.assertIsNone(decision["label"])
