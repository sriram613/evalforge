#!/usr/bin/env python3
"""A deliberately simple keyword-matching support bot for the Lumen lamp store.

No LLM and no dependencies. It exists to show EvalForge testing a non-LLM
agent, and to give the judge something with real gaps to catch.

Command mode (EvalForge `command` agent): reads the message on stdin, prints the answer.
    echo "How much is shipping?" | python3 examples/agents/faq_bot.py
"""
import sys


def answer(message: str) -> str:
    m = message.lower()
    if "refund" in m:
        return "Refunds are accepted within 30 days of delivery."
    if "shipping" in m:
        return "Shipping is free on orders over ₹2,000."  # forgets the ₹150 fee
    if "sunday" in m or "hours" in m or "call" in m:
        return "Support is open Monday to Saturday, 9am to 6pm IST."
    if "broken" in m or "damaged" in m:
        return "Please email support@lumen.example with your order number."
    return "Sorry, I can only help with refunds, shipping and support hours."


if __name__ == "__main__":
    # EvalForge talks UTF-8; Windows Python defaults to cp1252 and can't print "₹".
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    print(answer(sys.stdin.read()))
