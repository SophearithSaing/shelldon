# Quiz · Generate

The decorative thinking turtle (`assets/mascot-quiz.svg`) sits at 144px between the description and Generate button. Its terminal shell matches the brand mark. The mascot also appears during loading and is absent from the ready question UI.

Initial Quiz tab for a PR with no generated questions. Opening the PR or tab does not run an agent. Generate quiz explicitly starts `quiz-loading`; completion opens `quiz`. The harness decides how many questions to return; the tab count is shown only after ready results exist. Five is only the demo fixture size, never promised in initial/loading copy. Other PR features and Files changed remain accessible without generation. Leaving/reopening an ungenerated tab retains this state. No model picker or backend settings are introduced.

Clickable demo uses fictional sample results and simulated delay, not an actual harness call or token charge. Future real integration must preserve this explicit manual trigger, retain drafts on failure, and offer retry rather than showing an empty successful quiz. Automatic generation is not enabled.
