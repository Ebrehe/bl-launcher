#!/bin/sh
# BL Launcher, Settings > Open from Steam, with the Linux Steam client.
# Battlefield 3's launch options in Steam run this script before Proton:
#   sh "<this file>" %command%
# It starts the bl-native.exe next to itself. To keep the exe elsewhere, pass it
# explicitly before %command%:
#   sh "<this file>" "<bl-native.exe>" %command%
#
# Play: Steam's command is Proton opening the EA app's steam2ea:// link, which
# leads to the Battlelog website. Proton opens BL Launcher in BF3's prefix
# instead, inside Steam's game session.
# Game starts that come through Steam carry the game's arguments (a server join,
# campaign, co-op). They keep their command.
# Both use Proton's "run" verb instead of "waitforexitandrun", so they start next
# to an open launcher or EA app instead of waiting for it to exit.
#
# BL Launcher writes this file again when it starts: changes made here are lost.

case "${1-}" in
*.[Ee][Xx][Ee])
	exe=$1
	shift
	;;
*)
	dir=$(CDPATH= cd -- "$(dirname -- "$0")" 2>/dev/null && pwd) || dir=.
	exe=$dir/bl-native.exe
	;;
esac

play=1
for arg in "$@"; do
	case $arg in
	*[Ww][Ee][Bb][Mm][Oo][Dd][Ee]* | *[Rr][Ee][Qq][Uu][Ee][Ss][Tt][Ss][Tt][Aa][Tt][Ee]* | *[Cc][Mm][Dd][Pp][Aa][Rr][Aa][Mm][Ss]*)
		play=0
		;;
	esac
done

# Rebuild the arguments: append the new list after the old one, then drop the old one.
count=$#
prev=
next=keep
for arg in "$@"; do
	case $next in
	program)
		# The program Proton starts: BL Launcher instead of the steam2ea:// link,
		# without the game's arguments.
		set -- "$@" "$exe"
		next=drop
		continue
		;;
	drop)
		continue
		;;
	esac
	if [ "$arg" = --verb=waitforexitandrun ]; then
		arg=--verb=run
	else
		case $prev in
		proton | */proton)
			case $arg in
			waitforexitandrun | run)
				arg=run
				if [ "$play" = 1 ] && [ -n "$exe" ]; then
					next=program
				fi
				;;
			esac
			;;
		esac
	fi
	set -- "$@" "$arg"
	prev=$arg
done
shift "$count"

exec "$@"
