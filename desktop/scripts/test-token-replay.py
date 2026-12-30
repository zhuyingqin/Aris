"""Local-only tests. No account or project data needed."""
import json
from pathlib import Path
import runpy
import contextlib
import io
import unittest
from unittest.mock import Mock, mock_open, patch

SCRIPTS = Path(__file__).resolve().parent
paired = runpy.run_path(str(SCRIPTS / "token-paired.py"))
history = runpy.run_path(str(SCRIPTS / "token-history.py"))


class ReplayTest(unittest.TestCase):
    def test_continuity_checks_full_tools_and_system_without_recording_text(self):
        old = dict(tools=[{"name":"A"}, {"name":"B"}], system=["static"], messages=["private"])
        later = dict(old, messages=["private", "new"])
        self.assertEqual(paired["continuity"](None, old), {})
        report = paired["continuity"](old, later)
        self.assertEqual(report, dict(priorTools=2, commonTools=2, appendOnly=True))
        for changed in [dict(system=["new"]), dict(messages=["edited", "new"]),
                        dict(tools=[*old["tools"], {"name":"C"}])]:
            self.assertFalse(paired["continuity"](old, dict(later, **changed))["appendOnly"])
        later["tools"] = [{"name":"A"}, {"name":"B", "description":"changed"}]
        self.assertEqual(paired["continuity"](old, later)["commonTools"], 1)

    def test_projection_preserves_equivalence_but_no_identifiers(self):
        rows = history["project_rows"]([
            {"doi": "10.4321/Secret", "source": "unpublished", "title": "Hidden", "citedBy": 1457},
            {"doi": "https://doi.org/10.4321/SECRET", "source": "unpublished", "citedBy": 55},
            {"doi": None, "source": "private", "citedBy": None},
        ], 9)
        paired["validate"]([rows])
        self.assertEqual(paired["answer"](rows, "doi"), {"unique": 1, "missing": 1, "duplicates": 1})
        self.assertEqual(paired["answer"](rows, "group"), {"groups": [[1, 2, 2], [2, 1, 0]]})
        for text in ("secret", "4321", "unpublished", "hidden", "1457", "private"):
            self.assertNotIn(text, json.dumps(rows).lower())

    def test_extra_or_malformed_fields_never_pass_validation(self):
        good = {"doi": "", "group": 1, "score": 0}
        for value in [{"title": "private"}, {"doi": "10.1234/abc"}, {"group": True}, {"score": 181}]:
            with self.assertRaises(ValueError):
                paired["validate"]([[dict(good, **value)]])

    def test_independent_check(self):
        gold = {"groups": [[1, 2, 3]]}
        self.assertTrue(paired["check"](json.dumps(gold), gold))
        self.assertFalse(paired["check"]('{"groups":[[true,2,3]]}', gold))
        self.assertFalse(paired["check"]('{"groups":[[1,2,4]]}', gold))
        self.assertFalse(paired["check"]('{"groups":[[1,2,3]],"extra":1}', gold))

    def test_reject_overbudget_before_opening_gateway(self):
        sample = [{"doi": "", "group": 1, "score": 1}]
        with self.assertRaises(RuntimeError):
            paired["trial"]([sample] * 8, None, 6.9)

    def test_recheck_is_limited_to_a_recent_completed_three_case_peak_run(self):
        sample = [{"doi": "", "group": 1, "score": 1}]
        tasks = [sample] * 3
        log = Mock()
        with self.assertRaises(RuntimeError):
            paired["trial"](tasks, None, 6.9, routed=True, guided=True, recheck_from=log)
        with self.assertRaises(ValueError):
            paired["trial"](tasks, None, 7, routed=True, recheck_from=log)
        log.read_text.assert_not_called()
        rates = dict(model=paired["MODEL"], tier="peak", billing="tokens", inputRate=2,
                     cacheCreationRate=2, cacheReadRate=0.04, outputRate=8)
        header = dict(kind="start", model=paired["MODEL"], routed=True, start=100000, sizes=[1]*3, rates=rates)
        runs = [dict(kind="score", arm=a, case=i, used=True, correct=True)
                for i in (1, 2, 3) for a in ("baseline", "optimized")]
        with patch("time.time", return_value=100100):
            catalog = Mock()
            catalog.read_text.return_value = json.dumps(dict(
                fetchedAt=100099000, validUntil=100101000, peakBaseline=rates,
                models=[dict(rates, unrelated="private")]))
            self.assertEqual(paired["price"](catalog), rates)
            for bad in (dict(start=100), dict(rates=dict(rates, inputRate=3)), dict(sizes=[2]*3)):
                log.read_text.return_value = '\n'.join(map(json.dumps, [dict(header, **bad), *runs]))
                with self.assertRaises(ValueError):
                    paired["recheck_peak"](log, tasks)
            log.read_text.return_value = '\n'.join(map(json.dumps, [header, *runs]))
            self.assertEqual(paired["recheck_peak"](log, tasks)["source"], "historical-estimate")

    def test_identical_user_messages_on_both_arms_even_after_metering(self):
        seen = {}
        samples = [[{"doi": "", "group": 1, "score": 1}]] * 3
        def fake_run(binary, *args, item=None):
            if args == ("--describe",):
                return {"model": "test"}
            if args == ("--tool-specs",):
                return [{"name":"read_files"}, {"name":"DataQuery"}]
            if binary == paired["LOCAL"]:
                if item["mode"] == "route":
                    self.assertEqual(item["data"], samples[0])
                    self.assertEqual(item["previousSystemHint"],
                                     bool(item["previous"]) and item["optimized"] and stable)
                    return {"tools":[{"name":"DataQuery" if item["optimized"] else "read_files"}], "direct":False,
                            "hint":"query hint" if item["optimized"] and not stable else None,
                            "systemHint":"static guidance" if item["optimized"] and stable else None}
                return {"succeeded":1}
            tool = item["tools"][0]["name"]
            questions = [m["blocks"][0]["text"] for m in item["messages"] if m["role"]=="user"]
            self.assertTrue(all(isinstance(q, str) for q in questions))
            users = [m["blocks"] for m in item["messages"] if m["role"]=="user"]
            self.assertTrue(all(len(blocks) == 1 for blocks in users[:-1]))
            guided = routed and tool == "DataQuery"
            expected = [{"type":"text","text":"query hint"}] if guided and not stable else []
            self.assertEqual(users[-1][1:], expected)
            self.assertNotIn("query hint", str(item["system"]))
            self.assertEqual("static guidance" in item["system"], guided and stable)
            seen[tool] = questions
            first = item["messages"][-1]["role"] == "user"
            return {"usage":{"input_tokens":101,"output_tokens":10,"cache_read_input_tokens":0,
                             "cache_creation_input_tokens":0},"elapsed_ms":1,"text":"{}",
                    "tool_uses":[{"id":"1","name":tool,"input":"{}"}] if first else []}
        for routed, stable in [(False, False), (True, False), (True, True)]:
            log = Mock()
            log.exists.return_value = False
            log.open = mock_open()
            with contextlib.redirect_stdout(io.StringIO()), patch.dict(
                    paired["trial"].__globals__, {"run_json":fake_run, "price":lambda path: {}}):
                paired["trial"](samples, log, 3, routed)
            self.assertEqual(seen["read_files"], seen["DataQuery"])
            self.assertEqual(len(seen["DataQuery"]), 3)

    def test_offline_billing_ignores_other_models_and_ambiguous_rows(self):
        path, bill = Mock(), Mock()
        path.read_text.return_value = '\n'.join(map(json.dumps, [
            {"model":"test","start":30},
            {"kind":"response","sent":30,"received":34,"prompt":15,"output":20,"request":1,"arm":"a"},
            {"kind":"response","sent":40,"received":44,"prompt":15,"output":20,"request":2,"arm":"a"}
        ]))
        row = dict(model="test", createdAt=31, promptTokens=15, completionTokens=20, quota=100)
        bill.read_text.return_value = json.dumps({"items":[row, dict(row, model="other"),
            dict(row, createdAt=41), dict(row, createdAt=42)]})
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            paired["match_charges"](path, bill)
        result = json.loads(out.getvalue().splitlines()[-1])
        self.assertEqual(result["matched"], 1)
        self.assertEqual(result["quota"], {"a":100})


if __name__ == "__main__":
    unittest.main()
