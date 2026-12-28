menu(title='control' pos=0 mode='multiple')
{
	item(title='inside, no mode' cmd='x')
	item(title='inside, single' mode='single' cmd='x')
	item(title='inside, multiple' mode='multiple' cmd='x')
}
item(title='no mode' pos=1 cmd='x')
item(title='single' pos=2 mode='single' cmd='x')
item(title='multiple' pos=3 mode='multiple' cmd='x')
item(title='multi_unique' pos=4 mode='multi_unique' cmd='x')
item(title='multi_single' pos=5 mode='multi_single' cmd='x')
menu(title='menu, no mode' pos=6)
{
	item(title='inside it, multiple' mode='multiple' cmd='x')
}
item(title='count @sel.count, mode @sel.mode' pos=7 mode='multiple' cmd='x')
