menu(title='control' pos=0)
{
	item(title='one' cmd='x')
	item(title='two' cmd='x')
	item(title='three' cmd='x')
	item(title='four' cmd='x')
	item(title='at two' pos=indexof('two') cmd='x')
	item(title='three plus 1' pos=indexof('three', 1) cmd='x')
	item(title='one minus 1' pos=indexof('one', -1) cmd='x')
	item(title='no match' pos=indexof('nothing') cmd='x')
	item(title='no match, top' pos=indexof('nothing', 0, top) cmd='x')
}
