# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)

PORT ?= 8080

.PHONY: all sync serve check clean

all: check

sync:
	uv sync

serve: sync
	uv run uvicorn uzcode_ai_site.app:app --host 0.0.0.0 --port $(PORT) --reload

check: sync
	uv run python -c "from uzcode_ai_site.app import app; print(len(app.routes), 'routes')"

clean:
	rm -rf .venv dist
