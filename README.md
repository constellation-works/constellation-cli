# Constellation Hub

See which decisions need a person and which parts of a feature still need work.
The Hub reads records owned by other tools. Answers stay with their owners.

## Development

Use Python 3.11 or newer. Run `make check` from this checkout.
This is a source pilot. No installer or published distribution is available.

| Path | Ownership |
| --- | --- |
| `hub/` | Package maintainers own readers and views. |
| `starter/` | Copy once into a separate workspace. The team owns those files. |
| Outside the repository | Native tools own records, credentials and permissions. |
