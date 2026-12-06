"""The HTTP client refuses redirects, so the key never reaches another host. Two local
servers on 127.0.0.1 and a fake key; no external network."""

import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from curator_eval.provider import ChatClient, ProviderError  # noqa: E402

FAKE_KEY = "sk-fake-redirect-test-0000"


def serve(handler):
    server = HTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


class RedirectTest(unittest.TestCase):
    def setUp(self):
        self.seen = []
        seen = self.seen

        class Target(BaseHTTPRequestHandler):
            def handle_one_request(self):
                seen.append(self.client_address)
                super().handle_one_request()

            def do_GET(self):
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b"{}")

            do_POST = do_GET

            def log_message(self, *a):
                pass

        self.target = serve(Target)
        target_url = f"http://localhost:{self.target.server_port}/v1"

        class Redirector(BaseHTTPRequestHandler):
            code = 302

            def redirect(self):
                length = int(self.headers.get("Content-Length") or 0)
                self.rfile.read(length)
                self.send_response(self.code)
                # A fixed target: nothing from the request goes into the header.
                self.send_header("Location", target_url + "/redirected")
                self.send_header("Content-Length", "0")
                self.end_headers()

            do_GET = do_POST = redirect

            def log_message(self, *a):
                pass

        self.redirector_class = Redirector
        self.redirector = serve(Redirector)

    def tearDown(self):
        for server in (self.redirector, self.target):
            server.shutdown()
            server.server_close()

    def client(self):
        return ChatClient(f"http://127.0.0.1:{self.redirector.server_port}", FAKE_KEY,
                          timeout=5, max_retries=0)

    def test_redirects_are_refused_and_the_target_gets_nothing(self):
        for code in (301, 302, 303, 307, 308):
            self.redirector_class.code = code
            for call in (lambda c: c.list_models(), lambda c: c.chat({"model": "m"})):
                with self.subTest(code=code), self.assertRaises(ProviderError) as ctx:
                    call(self.client())
                message = str(ctx.exception)
                self.assertIn(f"HTTP {code}", message)
                self.assertIn("host localhost", message)
                self.assertNotIn(FAKE_KEY, message)
                self.assertNotIn(FAKE_KEY, repr(ctx.exception.body))
                self.assertEqual(ctx.exception.status, code)
        self.assertEqual(self.seen, [])


if __name__ == "__main__":
    unittest.main()
