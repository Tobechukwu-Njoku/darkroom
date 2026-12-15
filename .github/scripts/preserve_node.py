"""Preserve the complete pre-switch GHCR index before promoting main."""
import base64
import hashlib
import http.client
import json
import os

REPO = "tobechukwu-njoku/darkroom"
NODE = "sha256:2374dee55111bb2d5645666bf473a21c2af8da6e34a478b4af98ad9a36759315"
INDEX = "application/vnd.oci.image.index.v1+json"


def request(method, path, headers, data=None):
    conn = http.client.HTTPSConnection("ghcr.io", timeout=30)
    try:
        conn.request(method, path, body=data, headers=headers)
        response = conn.getresponse()
        return response.status, response.read()
    finally:
        conn.close()


def preserve(token):
    headers = {"Authorization": "Bearer " + token, "Accept": INDEX}
    manifests = f"/v2/{REPO}/manifests/"

    def verified(ref, allow_missing=False):
        status, body = request("GET", manifests + ref, headers)
        if allow_missing and status == 404:
            errors = json.loads(body)["errors"]
            if [e["code"] for e in errors] == ["MANIFEST_UNKNOWN"]:
                return None
        if status != 200:
            raise RuntimeError(f"cannot read {ref} (HTTP {status})")
        digest = "sha256:" + hashlib.sha256(body).hexdigest()
        if digest != NODE:
            raise RuntimeError(f"{ref} is {digest}, expected {NODE}")
        return body

    if verified("node-final", allow_missing=True) is None:
        # Only bootstrap from the known Node release. Keep the original bytes,
        # including both attestation descriptors. Never reconstruct the index.
        verified("latest")
        raw = verified(NODE)
        status, _ = request("PUT", manifests + "node-final", {
            **headers, "Content-Type": INDEX, "If-None-Match": "*",
        }, raw)
        if status != 201:
            raise RuntimeError(f"cannot create node-final (HTTP {status})")
        verified("node-final")
    print(f"Verified node-final at {NODE}")


if __name__ == "__main__":
    credentials = f"{os.environ['GITHUB_ACTOR']}:{os.environ['GH_TOKEN']}"
    basic = base64.b64encode(credentials.encode()).decode()
    status, body = request("GET", f"/token?service=ghcr.io&scope=repository:{REPO}:pull,push",
                           {"Authorization": "Basic " + basic})
    if status != 200:
        raise RuntimeError(f"cannot obtain GHCR token (HTTP {status})")
    preserve(json.loads(body)["token"])
