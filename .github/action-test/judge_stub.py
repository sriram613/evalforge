# Test double for the action smoke test: a "judge" that marks every rule met.
# Real suites use a model judge; this keeps the test free of models and keys.
import json, re, sys
sys.stdin.reconfigure(encoding="utf-8")
prompt = sys.stdin.read()
rules = re.findall(r"^\d+\. (.+)$", prompt.split("Expectations (")[1], re.M)
print(json.dumps({"checks": [{"expectation": r, "evidence": "stub", "met": True} for r in rules]}))
