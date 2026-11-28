#!/bin/sh
exec claude -p "Explain briefly what the following terminal text means and what to do next. Reply in the language it is written in. $(cat)"
