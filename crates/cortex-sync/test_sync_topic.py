#!/usr/bin/env python3
import urllib.request
import json
from datetime import datetime

url = "http://localhost:47474/api/sync/topic"
data = {
    "title": "Discussing Rust concurrency",
    "source": "claude desktop",
    "messages": [
        {"role": "user", "content": "How do I share state across async tasks safely?"},
        {"role": "assistant", "content": "Use `Arc<Mutex<T>>` or Tokio's `RwLock`."}
    ]
}

req = urllib.request.Request(url, data=json.dumps(data).encode("utf-8"), headers={"Content-Type": "application/json"})
try:
    with urllib.request.urlopen(req) as response:
         print(f"Status: {response.status}")
         print(f"Response: {response.read().decode('utf-8')}")
except Exception as e:
    print(f"Error: {e}")
