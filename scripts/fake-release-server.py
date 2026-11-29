#!/usr/bin/env python3
"""A stand-in for GitHub's releases, to test OTW's updates in a VM.

  fake-release-server.py PORT DIRECTORY TAG

Serves DIRECTORY's files as the assets of release TAG:
/releases/download/TAG/NAME. /releases/latest/download/NAME answers with a
redirect (302) there, as github.com does. A VM on QEMU's user network
reaches this computer at 10.0.2.2: build the image with
OTW_UPDATE_URL=http://10.0.2.2:PORT/releases and OTW_UPDATE_KEY=<the test
key's public half, 64 hex digits> (see docs/updates.md).
"""
import http.server
import os
import sys

port, root, tag = int(sys.argv[1]), sys.argv[2], sys.argv[3]
LATEST = "/releases/latest/download/"
HERE = f"/releases/download/{tag}/"


class Handler(http.server.BaseHTTPRequestHandler):
    def reply(self, code, data=b"", headers=()):
        self.send_response(code)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path.startswith(LATEST):
            return self.reply(302, headers=[("Location", HERE + self.path[len(LATEST):])])
        name = self.path[len(HERE):] if self.path.startswith(HERE) else ""
        path = os.path.join(root, name)
        if not name or "/" in name or name.startswith(".") or not os.path.isfile(path):
            return self.reply(404)
        self.reply(200, open(path, "rb").read(), [("Content-Type", "application/octet-stream")])


http.server.ThreadingHTTPServer(("0.0.0.0", port), Handler).serve_forever()
