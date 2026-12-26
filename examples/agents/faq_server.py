#!/usr/bin/env python3
"""The same FAQ bot served over HTTP, with bearer-token auth.

    DEMO_AGENT_TOKEN=demo-secret python3 examples/agents/faq_server.py

POST /chat  {"input": "..."}  ->  {"output": "..."}
Requests without `Authorization: Bearer $DEMO_AGENT_TOKEN` get 401.
Standard library only.
"""
import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer

from faq_bot import answer

TOKEN = os.environ.get("DEMO_AGENT_TOKEN")
PORT = int(os.environ.get("PORT", "8765"))


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        if self.path != "/chat":
            return self.reply(404, {"error": "not found"})
        if TOKEN and self.headers.get("Authorization") != f"Bearer {TOKEN}":
            return self.reply(401, {"error": "missing or wrong bearer token"})
        length = int(self.headers.get("Content-Length", 0))
        try:
            message = json.loads(self.rfile.read(length))["input"]
        except (ValueError, KeyError):
            return self.reply(400, {"error": 'expected JSON body {"input": "..."}'})
        self.reply(200, {"output": answer(message)})

    def reply(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass  # keep the terminal quiet


if __name__ == "__main__":
    auth = "on" if TOKEN else "OFF (set DEMO_AGENT_TOKEN to require a token)"
    print(f"FAQ bot on http://127.0.0.1:{PORT}/chat · auth {auth}")
    HTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
