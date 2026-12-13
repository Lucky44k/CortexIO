# One interface. Every filesystem.

A directory should feel familiar whether it lives on this machine, inside an archive or on a server. Operations that a location supports appear close to the files they affect. Where the underlying semantics differ, the UI presents the available action and its consequences.

CortexIO favors an offline, Linux-native process with predictable resource use. It delegates to system services for desktop integration, credentials and mounts. The storage paths and extension manifest format are documented so an owner can maintain the application independently.

Data integrity comes first. Existing destinations survive conflicts. Completed files publish from staging where the backend permits it. Cancellation stops between safe boundaries and during streamed transfers. Errors identify the failed operation and any limits to recovery.
