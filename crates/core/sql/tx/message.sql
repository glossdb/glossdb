-- Who and why go with the snapshot. The call's id makes a call that was sent twice findable.
CALL lake.set_commit_message(getvariable('actor'), getvariable('reason'), extra_info => getvariable('call'));
