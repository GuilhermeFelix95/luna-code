import json
import os
import sys


def main() -> None:
    mode = sys.argv[1] if len(sys.argv) > 1 else "ping"
    raw = sys.stdin.read().strip()
    payload = json.loads(raw) if raw else {}

    agent = os.environ.get("LUNA_AGENT") or payload.get("agent") or "agente"
    workspace = os.environ.get("LUNA_WORKSPACE_PATH") or payload.get("workspace_path") or ""

    if mode == "startup":
        print(json.dumps({"log": "Hello Luna iniciado com sucesso"}))
    elif mode == "turn":
        body = f"Turno concluído ({agent})"
        if workspace:
            body += f" em {os.path.basename(workspace)}"
        print(
            json.dumps(
                {
                    "toast": {
                        "title": "Hello Luna",
                        "body": body,
                        "level": "info",
                    },
                    "log": body,
                }
            )
        )
    else:
        print(
            json.dumps(
                {
                    "toast": {
                        "title": "Hello Luna",
                        "body": "Plugin funcionando perfeitamente!",
                        "level": "info",
                    },
                    "message": "Ping executado com sucesso",
                }
            )
        )


if __name__ == "__main__":
    main()
