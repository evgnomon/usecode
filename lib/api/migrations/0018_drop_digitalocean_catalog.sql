-- License-Identifier: HGL
-- Copyright (C) The Usecode Authors (see AUTHORS)

-- DigitalOcean is no longer a provider: drop its rows from the catalog
-- tables, which only mirror what the providers offer. Users' stored
-- credentials and servers are left as they are; the API skips providers it
-- does not know.

DELETE FROM server_type_mappings WHERE provider = 'digitalocean';
DELETE FROM location_mappings WHERE provider = 'digitalocean';
DELETE FROM provider_resources WHERE provider = 'digitalocean';
