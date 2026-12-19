# barkcli | Desktop conversation

For [Conversation navigation](<web/src/CONTEXT.md>) read the local contract.

## Inputs

- [web/src](<web/src>)
- [desktop/src](<desktop/src>)
- [barkcli-core](<barkcli-core>)
- [docs/design/native-ux.md](<docs/design/native-ux.md>)

## Process and check

Trace the UI action across the desktop bridge to core. Run cargo test and verify the affected interaction in the native app separately.

## Output

Keep the change in the owning source tree. Report the changed paths and evidence for **desktop conversation**. Identify any check that could not run.
