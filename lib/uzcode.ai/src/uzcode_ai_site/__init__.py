# License-Identifier: HGL
# Copyright (C) The uzcode Authors (see AUTHORS)

def main() -> None:
    import uvicorn

    uvicorn.run("uzcode_ai_site.app:app", host="0.0.0.0", port=8080, reload=True)
