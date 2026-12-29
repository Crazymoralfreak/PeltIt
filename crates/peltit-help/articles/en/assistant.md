# The assistant

The assistant understands plain words: it explains the report of a bake, builds and runs a pipeline, and finds answers in the help.

## Choose a model

PeltIt does not contain a language model. On the page **Assistant** press **Set up** and give your own:

- **Ollama or LM Studio** run on this computer, and messages do not leave it. Start the program, press its name and choose a model. The model has to be able to call tools.
- **A service elsewhere** that speaks the OpenAI protocol: its address, a key and the switch **Use servers elsewhere**. Messages and details of the project will go there. The key is kept in the key store of the system.

## You decide

- The assistant only proposes a change of the project. You see what will change and press **Accept** or **Decline**. What you accept is undone in one step.
- It sees files only in the folders you opened under **Access**.
- Replacing files, deleting recipes, downloading neural networks and servers elsewhere are off at first, and each is allowed on its own.
- **Stop** ends both the answer and the work it began.

## Tools of other programs

The assistant can use MCP servers, for example that of Blender. Add a program or an address, and it asks before every call. For each tool you can choose **Ask**, **Allow** or **Deny**. Such a program runs with your rights: add only those you trust.

## PeltIt for other programs

Programs with MCP can work with PeltIt themselves: copy the text under **Connect another program to PeltIt** into their settings. The same folders and permissions hold for them.

Neither the assistant nor other programs render Substance materials: the licence of Adobe asks for that.
