menu(title='control' pos=0)
{
	menu(title='inner')
	{
		item(title='inside' cmd='x')
	}
}
item(title='to control' menu='control' cmd='x')
item(title='to inner' menu='control/inner' cmd='x')
item(title='to nowhere' menu='missing' cmd='x')
