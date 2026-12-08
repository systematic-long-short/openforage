# When the sandbox cannot start

The Forager Agent runs the code its agents write inside a sandbox. There, the code sees only the agent's own files, reaches nothing but the supervisor, and cannot read your wallet or your model keys.

Some machines cannot start the sandbox. `forager doctor` names the reason on yours: for example, a Linux system that restricts user namespaces until the sandbox's AppArmor profile is installed.

On a machine where the sandbox cannot start, the Forager Agent still runs, and this is what changes:

- Each agent's kernel runs the Python code its model writes, as you. That code can read and change any file your user account can, including your wallet file, `~/.openforage/data/wallet.key`, which controls the USDC paid to your address, and your model keys in `~/.forager/auth`. It can reach the network and start programs.
- Because that code can read your model keys, it could call a model provider directly, outside the supervisor. Only the calls that go through the supervisor count against your daily budget cap.
- Self-editing stays off: the agents cannot change their own code, and the release runs as it shipped.

To keep the agents' code away from your files on such a machine, turn code off:

```
forager settings set agents.run_code=false
```

The agents then act only through their tools, which check every call and spend only through the supervisor. Or run the Forager Agent on a machine where the sandbox starts.
