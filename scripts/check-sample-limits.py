#!/usr/bin/env python3
"""Run in one of the sample folders under scripts/with-hermet-dev.sh on fresh local storage."""

import http.client
from pathlib import Path
import time

site = Path.cwd().name
port = {"shop": 8788, "law": 8789, "knowledge-base": 8790}[site]
origin = f"http://127.0.0.1:{port}"


def request(ip, path, body=None, cookie=None):
    headers = {"Origin": origin, "Sec-Fetch-Site": "same-origin", "CF-Connecting-IP": ip}
    if cookie:
        headers["Cookie"] = cookie
    if body is not None:
        headers["Content-Type"] = "application/x-www-form-urlencoded"
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request("GET" if body is None else "POST", path, body, headers)
        response = conn.getresponse()
        response.read()
        return response.status, response.getheader("Set-Cookie", "").split(";")[0]
    finally:
        conn.close()


# The local binding resets at the start of each minute. Retry with fresh clients if
# that happens during a run. Use invalid input for forms to avoid writing data.
for attempt in range(2):
    minute = int(time.time()) // 60
    ip = f"192.0.2.{attempt + 1}"
    statuses = [request(ip, "/login", "")[0] for _ in range(30)]
    refused = request(ip, "/login", "name=reader")
    accepted, cookie = request(f"192.0.2.{attempt + 3}", "/login", f"name=reader{attempt}")
    # Signed in as a new user, the refused IP is still refused.
    signed_in = request(ip, "/login", "name=reader", cookie)
    if site == "knowledge-base":
        search = [request(ip, "/api/search?q=cache")[0] for _ in range(61)]
    if site == "law":
        favorites = [request(ip, "/favorites/toggle", "", cookie)[0] for _ in range(60)]
        # A logged-in reader has the same counter even after changing IP.
        favorites.append(request("192.0.2.10", "/favorites/toggle", "slug=kenpo&num=1", cookie)[0])
    if minute == int(time.time()) // 60:
        break

if statuses != [422] * 30 or refused != (429, "") or accepted != 303 or not cookie or signed_in != (429, ""):
    raise SystemExit(f"{site}: unexpected login results {statuses}, {refused[0]}, {accepted}, {signed_in[0]}")
if site == "knowledge-base" and search != [200] * 60 + [429]:
    raise SystemExit(f"unexpected search results {search}")
if site == "law" and favorites != [400] * 60 + [429]:
    raise SystemExit(f"unexpected favorites results {favorites}")
print(f"{site} request limits passed")
