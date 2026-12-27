# Semantic review · Generate

The decorative laptop turtle (`assets/mascot-semantic-review.svg`) sits at 144px between the description and Generate button. The connected excerpts beside it suggest grouping related changes. The mascot also appears during loading and is absent from ready code and conversation panels.

Initial Semantic review tab. Generate semantic review explicitly starts `semantic-loading`; opening a PR or entering the tab does not start a pass. The group count is absent until ready results exist. Files changed is always available without generation. No group-level question action is provided.

Prototype generation uses fixed groups and a labeled simulated delay; it does not call a harness or consume tokens. Future integration should retain the explicit manual trigger and offer error/retry states without deleting source or conversation drafts. Automatic generation is not enabled.
