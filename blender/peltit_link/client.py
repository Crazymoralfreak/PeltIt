# SPDX-License-Identifier: Apache-2.0
"""The link to PeltIt: a WebSocket to this computer, on a thread of its own.

Nothing here knows Blender. See docs/LINK.md in the repository of PeltIt.
"""

import base64
import json
import os
import queue
import select
import socket
import struct
import sys
import threading

import numpy as np

PROTOCOL = 1
MOST_REPLY = 1 << 16

OFF, LOOKING, OLD, READY, SENDING = "OFF", "LOOKING", "OLD", "READY", "SENDING"


def card_file():
    """Where PeltIt tells its port and the key."""
    own = os.environ.get("PELTIT_LINK")
    if own:
        return own
    home = os.path.expanduser("~")
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA") or os.path.join(home, "AppData", "Local")
    elif sys.platform == "darwin":
        base = os.path.join(home, "Library", "Application Support")
    else:
        base = os.environ.get("XDG_DATA_HOME") or os.path.join(home, ".local", "share")
    return os.path.join(base, "PeltIt", "link.json")


class Lost(Exception):
    """The link has ended."""


class Wire:
    """One connection."""

    def __init__(self, port):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=5)
        self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.rest = b""
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (
                f"GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
                f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
                "Sec-WebSocket-Version: 13\r\n\r\n"
            ).encode()
        )
        while b"\r\n\r\n" not in self.rest:
            self._more()
            if len(self.rest) > MOST_REPLY:
                raise Lost
        head, self.rest = self.rest.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n", 1)[0]:
            raise Lost

    def _more(self):
        data = self.sock.recv(65536)
        if not data:
            raise Lost
        self.rest += data

    def _take(self, count):
        while len(self.rest) < count:
            self._more()
        out, self.rest = self.rest[:count], self.rest[count:]
        return out

    def _frame(self, kind, data):
        mask = os.urandom(4)
        size = len(data)
        if size < 126:
            head = struct.pack("!BB", 0x80 | kind, 0x80 | size)
        elif size < 1 << 16:
            head = struct.pack("!BBH", 0x80 | kind, 0x80 | 126, size)
        else:
            head = struct.pack("!BBQ", 0x80 | kind, 0x80 | 127, size)
        self.sock.sendall(head + mask)
        # Piece by piece: a model may take gigabytes.
        whole = np.frombuffer(data, np.uint8)
        step = 1 << 22
        key = np.tile(np.frombuffer(mask, np.uint8), step // 4)
        for at in range(0, size, step):
            piece = whole[at : at + step]
            self.sock.sendall((piece ^ key[: len(piece)]).tobytes())

    def say(self, message):
        self._frame(1, json.dumps(message).encode())

    def give(self, data):
        self._frame(2, data)

    def hear(self):
        """The next message of PeltIt."""
        while True:
            first, size = self._take(2)
            if size == 126:
                (size,) = struct.unpack("!H", self._take(2))
            elif size > 126:
                raise Lost
            if size > MOST_REPLY:
                raise Lost
            data = self._take(size)
            kind = first & 15
            if kind == 1:
                return json.loads(data)
            if kind == 8:
                raise Lost
            if kind == 9:
                self._frame(10, data)

    def close(self):
        try:
            self.sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.sock.close()


class Client:
    """Keeps the link and comes back when it is lost."""

    def __init__(self, program):
        self.program = program
        self.state = LOOKING
        # What became of the things sent: (tag, "taken" or a reason).
        self.answers = queue.SimpleQueue()
        self._jobs = queue.SimpleQueue()
        self._stop = threading.Event()
        self._wire = None
        # Wakes the thread, which waits for PeltIt and for us at once.
        self._bell, self._ear = socket.socketpair()
        self._thread = threading.Thread(target=self._run, name="PeltIt", daemon=True)
        self._thread.start()

    def send(self, tag, header, payloads):
        """False while something is on its way or nobody listens."""
        if self.state != READY:
            return False
        self.state = SENDING
        self._jobs.put((tag, header, payloads))
        self._bell.send(b"x")
        return True

    def stop(self):
        self._stop.set()
        self.state = OFF
        self._bell.send(b"x")
        wire = self._wire
        if wire:
            wire.close()
        self._thread.join(2)

    def _join(self):
        try:
            with open(card_file(), encoding="utf-8") as file:
                card = json.load(file)
            port, key = int(card["port"]), str(card["key"])
        except (OSError, ValueError, KeyError, TypeError):
            return None
        wire = Wire(port)
        try:
            wire.say({"protocol": PROTOCOL, "key": key, "program": self.program})
            answer = wire.hear()
            if answer.get("type") == "version":
                self.state = OLD
                raise Lost
            if answer.get("type") != "welcome":
                raise Lost
        except BaseException:
            wire.close()
            raise
        wire.sock.settimeout(None)
        return wire

    def _run(self):
        wait = 0.5
        while not self._stop.is_set():
            job = None
            try:
                self._wire = self._join()
                if self._wire:
                    wait = 0.5
                    self.state = READY
                    while not self._stop.is_set():
                        ready, _, _ = select.select([self._wire.sock, self._ear], [], [])
                        if self._ear in ready:
                            self._ear.recv(64)
                        elif self._wire.sock in ready:
                            # Nothing was asked: it can only be the end.
                            self._wire.hear()
                        while not self._stop.is_set():
                            try:
                                job = self._jobs.get_nowait()
                            except queue.Empty:
                                break
                            tag, header, payloads = job
                            self._wire.say(header)
                            for data in payloads:
                                self._wire.give(data)
                            answer = self._wire.hear()
                            taken = answer.get("type") == "taken"
                            told = "taken" if taken else str(answer.get("reason", "internal"))
                            job = None
                            self.state = READY
                            self.answers.put((tag, told))
            except (Lost, OSError, ValueError, AttributeError):
                pass
            if self._wire:
                self._wire.close()
                self._wire = None
            if self._stop.is_set():
                break
            if self.state != OLD:
                self.state = LOOKING
            if job:
                self.answers.put((job[0], "lost"))
            self._stop.wait(wait)
            wait = min(wait * 1.5, 3.0)
        self._bell.close()
        self._ear.close()
